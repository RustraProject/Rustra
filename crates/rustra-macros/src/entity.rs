use crate::runtime;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Error, Field, FnArg, ForeignItemFn, ItemStruct, LitInt, LitStr, Pat, Result};

#[derive(Default)]
struct Column {
    key: bool,
    generated: bool,
    unique: bool,
    created: bool,
    updated: bool,
    length: Option<usize>,
}
impl Column {
    fn parse(field: &Field) -> Result<Self> {
        let mut col = Column::default();
        for attr in field.attrs.iter().filter(|a| a.path().is_ident("column")) {
            attr.parse_nested_meta(|m| {
                if m.path.is_ident("key") {
                    col.key = true;
                } else if m.path.is_ident("generated") {
                    col.generated = true;
                } else if m.path.is_ident("unique") {
                    col.unique = true;
                } else if m.path.is_ident("created") {
                    col.created = true;
                } else if m.path.is_ident("updated") {
                    col.updated = true;
                } else if m.path.is_ident("length") {
                    col.length = Some(m.value()?.parse::<LitInt>()?.base10_parse()?);
                } else {
                    return Err(m.error("unknown column option"));
                }
                Ok(())
            })?;
        }
        if col.length == Some(0)
            || (col.generated && !col.key)
            || (col.created && col.updated)
            || (col.key && (col.created || col.updated))
        {
            return Err(Error::new_spanned(field, "invalid column flags or length"));
        }
        Ok(col)
    }
}

fn identifier(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && s.len() <= 63
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

pub fn derive(input: ItemStruct) -> Result<TokenStream> {
    let k = runtime()?;
    let pg = quote!(#k::postgres);
    let name = &input.ident;
    let mut table = None;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("entity")) {
        attr.parse_nested_meta(|m| {
            if !m.path.is_ident("table") || table.is_some() {
                return Err(m.error("specify one table"));
            }
            table = Some(m.value()?.parse::<LitStr>()?.value());
            Ok(())
        })?;
    }
    let table = table
        .filter(|s| identifier(s))
        .ok_or_else(|| Error::new_spanned(name, "use #[entity(table = \"lower_case\")]"))?;
    if !input.generics.params.is_empty() {
        return Err(Error::new_spanned(name, "map concrete entity types"));
    }
    let mut cols = Vec::new();
    for field in &input.fields {
        let id = field
            .ident
            .as_ref()
            .filter(|id| identifier(&id.to_string()))
            .ok_or_else(|| Error::new_spanned(field, "expected a lower_case field"))?;
        cols.push((id, &field.ty, Column::parse(field)?));
    }
    let mut keys = cols.iter().filter(|(_, _, c)| c.key);
    let Some((key, key_ty, _)) = keys.next() else {
        return Err(Error::new_spanned(name, "mark one #[column(key)]"));
    };
    if keys.next().is_some() {
        return Err(Error::new_spanned(
            name,
            "ambiguous key: only one column may be the key",
        ));
    }
    let fields = cols
        .iter()
        .map(|(id, _, _)| id.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let mut create = Vec::new();
    let mut modify = Vec::new();
    let mut assignments = Vec::new();
    let mut checks = Vec::new();
    let mut finders = Vec::new();
    let mut sort = Vec::new();
    for (id, ty, c) in &cols {
        let field = id.to_string();
        sort.push(field.clone());
        if let Some(len) = c.length {
            checks.push(quote!{if self.#id.chars().count()>#len{return Err(#pg::DataError::InvalidInput);}});
        }
        if !c.generated && !c.created && !c.updated {
            create.push(*id);
        }
        if c.updated {
            assignments.push(format!(
                "{id} = (extract(epoch from clock_timestamp()) * 1000)::bigint"
            ));
        } else if !c.key && !c.created {
            modify.push(*id);
            assignments.push(format!("{id} = ${}", modify.len()));
        }
        if c.unique {
            let find = format_ident!("find_by_{id}");
            let exists = format_ident!("exists_by_{id}");
            let lookup = format!("SELECT {fields} FROM {table} WHERE {id} = $1");
            let check = format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE {id} = $1)");
            finders.push(quote!{
                pub async fn #find(conn:&mut #pg::PgConnection,value:&#ty)->Result<Option<Self>,#pg::DataError>{
                    Ok(#pg::sqlx::query_as::<_,Self>(#lookup).bind(value).fetch_optional(conn).await?)
                }
                pub async fn #exists(conn:&mut #pg::PgConnection,value:&#ty)->Result<bool,#pg::DataError>{
                    Ok(#pg::sqlx::query_scalar(#check).bind(value).fetch_one(conn).await?)
                }
            });
        }
    }
    if create.is_empty() || assignments.is_empty() {
        return Err(Error::new_spanned(name, "expected a writable column"));
    }
    let names = create
        .iter()
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = (1..=create.len())
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let insert =
        format!("INSERT INTO {table} ({names}) VALUES ({placeholders}) RETURNING {fields}");
    let update = format!(
        "UPDATE {table} SET {} WHERE {key} = ${} RETURNING {fields}",
        assignments.join(", "),
        modify.len() + 1
    );
    let by_id = format!("SELECT {fields} FROM {table} WHERE {key} = $1");
    let delete = format!("DELETE FROM {table} WHERE {key} = $1");
    let base = format!("SELECT {fields} FROM {table} ORDER BY ");
    let tie = format!(", {key} ASC LIMIT $1 OFFSET $2");
    Ok(quote! {
        impl #name {
            pub const TABLE:&'static str=#table;
            fn check_fields(&self)->Result<(),#pg::DataError>{ #(#checks)* Ok(()) }
            pub async fn insert(&self,conn:&mut #pg::PgConnection)->Result<Self,#pg::DataError>{
                self.check_fields()?;
                Ok(#pg::sqlx::query_as::<_,Self>(#insert)#(.bind(&self.#create))*.fetch_one(conn).await?)
            }
            pub async fn update(&self,conn:&mut #pg::PgConnection)->Result<Option<Self>,#pg::DataError>{
                self.check_fields()?;
                Ok(#pg::sqlx::query_as::<_,Self>(#update)#(.bind(&self.#modify))*.bind(&self.#key).fetch_optional(conn).await?)
            }
            pub async fn find_by_id(conn:&mut #pg::PgConnection,id:#key_ty)->Result<Option<Self>,#pg::DataError>{
                Ok(#pg::sqlx::query_as::<_,Self>(#by_id).bind(id).fetch_optional(conn).await?)
            }
            pub async fn delete_by_id(conn:&mut #pg::PgConnection,id:#key_ty)->Result<bool,#pg::DataError>{
                Ok(#pg::sqlx::query(#delete).bind(id).execute(conn).await?.rows_affected()==1)
            }
            pub async fn page(conn:&mut #pg::PgConnection,sort:&str,descending:bool,limit:i64,offset:i64)->Result<Vec<Self>,#pg::DataError>{
                if !(1..=100).contains(&limit)||offset<0 {return Err(#pg::DataError::InvalidInput);}
                let sql = match (sort,descending) {
                    #(
                        (#sort,true) => concat!(#base,#sort," DESC",#tie),
                        (#sort,false) => concat!(#base,#sort," ASC",#tie),
                    )*
                    _ => return Err(#pg::DataError::InvalidInput),
                };
                Ok(#pg::sqlx::query_as::<_,Self>(sql).bind(limit).bind(offset).fetch_all(conn).await?)
            }
            #(#finders)*
        }
    })
}

pub fn query(sql: LitStr, decl: ForeignItemFn) -> Result<TokenStream> {
    let k = runtime()?;
    let text = sql.value();
    let sig = decl.sig;
    if sig.asyncness.is_none()
        || !text
            .trim_start()
            .to_ascii_uppercase()
            .starts_with("SELECT ")
        || text.contains(';')
    {
        return Err(Error::new_spanned(
            &sig,
            "expected one SELECT and an async function declaration",
        ));
    }
    let mut params = Vec::new();
    for arg in &sig.inputs {
        let FnArg::Typed(field) = arg else {
            return Err(Error::new_spanned(
                arg,
                "use a connection as the first argument",
            ));
        };
        let Pat::Ident(id) = field.pat.as_ref() else {
            return Err(Error::new_spanned(field, "expected named arguments"));
        };
        params.push(&id.ident);
    }
    let Some((conn, args)) = params.split_first() else {
        return Err(Error::new_spanned(&sig, "missing connection"));
    };
    let mut seen = std::collections::BTreeSet::new();
    for part in text.split('$').skip(1) {
        let number = part
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse::<usize>()
            .map_err(|_| Error::new_spanned(&sql, "use numbered SQL parameters"))?;
        seen.insert(number);
    }
    if seen.into_iter().ne(1..=args.len()) {
        return Err(Error::new_spanned(
            sql,
            "bind each declared parameter in order from $1",
        ));
    }
    let vis = decl.vis;
    Ok(quote! {
        #vis #sig{
            Ok(#k::postgres::sqlx::query_as(#sql)#(.bind(#args))*.fetch_all(#conn).await?)
        }
    })
}
