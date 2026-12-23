//! Bounded GraphQL queries and mutations. One snapshot and one author batch per request.
use crate::{Caller, Error, Event, Gateway, HISTORY};
use async_graphql::{
    Context, EmptySubscription, ErrorExtensions, Object, Request, Schema, SimpleObject,
    parser::types::{ExecutableDocument, Selection, SelectionSet},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State, rejection::JsonRejection},
    http::HeaderMap,
    routing::post,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{OnceLock, atomic::Ordering},
};

pub const MAX_DEPTH: usize = 4;
pub const MAX_COST: usize = 512;

struct Query;
struct Mutation;
type Api = Schema<Query, Mutation, EmptySubscription>;
struct Batch {
    caller: Caller,
    app: Gateway,
    room: String,
    history: OnceLock<Result<Vec<Event>, Error>>,
    authors: OnceLock<HashMap<String, Author>>,
}

impl Gateway {
    /// Count room-wide author aggregate loads, including across requests.
    pub fn author_batches(&self) -> usize {
        self.author_batches.load(Ordering::Relaxed)
    }
}

impl Batch {
    fn events(&self) -> async_graphql::Result<&[Event]> {
        self.history
            .get_or_init(|| self.app.rooms.history(&self.caller, &self.room))
            .as_deref()
            .map_err(|e| failure(*e))
    }
    fn author(&self, id: &str) -> async_graphql::Result<&Author> {
        let events = self.events()?;
        // One grouped aggregate over the authorized snapshot, shared across aliases.
        let authors = self.authors.get_or_init(|| {
            self.app.author_batches.fetch_add(1, Ordering::Relaxed);
            let mut authors = HashMap::new();
            for ev in events {
                let author = authors.entry(ev.author.clone()).or_insert_with(|| Author {
                    subject: ev.author.clone(),
                    message_count: 0,
                });
                author.message_count += 1;
            }
            authors
        });
        authors.get(id).ok_or_else(|| failure(Error::Unavailable))
    }
}

fn failure(error: Error) -> async_graphql::Error {
    async_graphql::Error::new(error.to_string())
        .extend_with(|_, ext| ext.set("code", error.to_string()))
}

#[derive(SimpleObject)]
struct Author {
    subject: String,
    message_count: i32,
}

struct Entry(usize);

#[Object]
impl Entry {
    async fn id<'a>(&self, ctx: &Context<'a>) -> async_graphql::Result<&'a str> {
        Ok(&ctx.data::<Batch>()?.events()?[self.0].id)
    }
    async fn text<'a>(&self, ctx: &Context<'a>) -> async_graphql::Result<&'a str> {
        Ok(&ctx.data::<Batch>()?.events()?[self.0].text)
    }
    async fn trace_id<'a>(&self, ctx: &Context<'a>) -> async_graphql::Result<&'a str> {
        Ok(&ctx.data::<Batch>()?.events()?[self.0].trace_id)
    }
    async fn author<'a>(&self, ctx: &Context<'a>) -> async_graphql::Result<&'a Author> {
        let batch = ctx.data::<Batch>()?;
        batch.author(&batch.events()?[self.0].author)
    }
    async fn previous(&self) -> Option<Entry> {
        self.0.checked_sub(1).map(Entry)
    }
}

#[Object]
impl Query {
    #[graphql(complexity = "1 + HISTORY * child_complexity")]
    async fn messages(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Entry>> {
        let batch = ctx.data::<Batch>()?;
        Ok((0..batch.events()?.len()).map(Entry).collect())
    }
}

#[derive(SimpleObject)]
struct Receipt {
    id: String,
    trace_id: String,
}

#[Object]
impl Mutation {
    #[graphql(complexity = "64 + child_complexity")]
    async fn publish(&self, ctx: &Context<'_>, text: String) -> async_graphql::Result<Receipt> {
        let batch = ctx.data::<Batch>()?;
        let ev = batch
            .app
            .rooms
            .publish(&batch.caller, &batch.room, &text)
            .map_err(failure)?;
        Ok(Receipt {
            id: ev.id,
            trace_id: ev.trace_id,
        })
    }
}

// Bound fragment expansion before library validation traverses the document.
fn bounded(
    doc: &ExecutableDocument,
    fields: &SelectionSet,
    depth: usize,
    budget: &mut usize,
) -> bool {
    if depth > 16 {
        return false;
    }
    for sel in &fields.items {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        let child = match &sel.node {
            Selection::Field(field) => &field.node.selection_set.node,
            Selection::InlineFragment(inline) => &inline.node.selection_set.node,
            Selection::FragmentSpread(fragment) => {
                let Some(def) = doc.fragments.get(&fragment.node.fragment_name.node) else {
                    return false;
                };
                &def.node.selection_set.node
            }
        };
        if !bounded(doc, child, depth + 1, budget) {
            return false;
        }
    }
    true
}

fn reject(code: &str) -> Json<Value> {
    Json(json!({"data":null,"errors":[{"message":code,"extensions":{"code":code}}]}))
}
async fn execute(
    State((app, api)): State<(Gateway, Api)>,
    Path(room): Path<String>,
    headers: HeaderMap,
    body: Result<Json<Request>, JsonRejection>,
) -> Json<Value> {
    let caller = match app.authenticate(&headers).await {
        Ok(user) => user,
        Err(e) => return reject(&e.to_string()),
    };
    if let Err(e) = caller.check(&room, false) {
        return reject(&e.to_string());
    }
    let Ok(Json(mut req)) = body else {
        return reject("invalid_input");
    };
    let Ok(doc) = req.parsed_query() else {
        return reject("invalid_query");
    };
    let mut budget = 1024;
    if !doc
        .operations
        .iter()
        .all(|(_, op)| bounded(doc, &op.node.selection_set.node, 0, &mut budget))
    {
        return reject("query_limit");
    }
    let batch = Batch {
        app,
        caller,
        room,
        history: OnceLock::new(),
        authors: OnceLock::new(),
    };
    let mut response = api.execute(req.data(batch)).await;
    for err in &mut response.errors {
        if err.extensions.is_none() {
            let code = match err.message.as_str() {
                "Query is too complex." => "query_cost",
                "Query is nested too deep." => "query_depth",
                _ => "invalid_query",
            };
            err.extensions
                .get_or_insert_with(Default::default)
                .set("code", code);
        }
    }
    serde_json::to_value(response)
        .map(Json)
        .unwrap_or_else(|_| reject("unavailable"))
}

pub(crate) fn router(app: Gateway) -> Router {
    let schema = Schema::build(Query, Mutation, EmptySubscription)
        .limit_depth(MAX_DEPTH)
        .limit_recursive_depth(16)
        .limit_directives(8)
        .limit_complexity(MAX_COST)
        .disable_introspection()
        .finish();
    Router::new()
        .route("/rooms/{room}/graphql", post(execute))
        .layer(DefaultBodyLimit::max(32 * 1024))
        .with_state((app, schema))
}
