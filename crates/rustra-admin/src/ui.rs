use super::*;
use axum::response::Html;
use std::fmt::Write;

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn editor(html: &mut String, r: &Resource, user: &Identity, item: Option<&Record>) {
    let (action, label) = match item {
        Some(row) => (
            format!("/admin/{}/{}/update", r.name, row.id),
            "Save changes",
        ),
        None => (format!("/admin/{}", r.name), "Create record"),
    };
    let allowed = |f: &&Field| allows(user, f.read) && allows(user, f.write);
    if !r.fields.iter().any(|f| allowed(&f)) {
        return;
    }
    write!(html, "<form method=post action=\"{action}\">").unwrap();
    for field in r.fields.iter().filter(allowed) {
        let key = field.name;
        let value = item
            .and_then(|row| row.fields.get(key))
            .map_or_else(String::new, |v| escape(v));
        write!(
            html,
            "<label>{key}<input name=\"{key}\" maxlength=1024 value=\"{value}\"></label>"
        )
        .unwrap();
    }
    write!(html, "<button>{label}</button></form>").unwrap();
}
fn pager(html: &mut String, page: &Page, offset: u32, label: &str) {
    let limit = page.limit();
    write!(html,r#"<form method=get><input type=hidden name=offset value="{offset}"><input type=hidden name=limit value="{limit}">"#).unwrap();
    if let (Some(k), Some(v)) = (&page.field, &page.value) {
        write!(
            html,
            r#"<input type=hidden name=field value="{}"><input type=hidden name=value value="{}">"#,
            escape(k),
            escape(v)
        )
        .unwrap();
    }
    write!(html, "<button>{label}</button></form>").unwrap();
}
pub(super) fn render(
    r: &Resource,
    user: &Identity,
    records: &[Record],
    page: &Page,
    more: bool,
) -> Html<String> {
    let mut html = String::from(include_str!("header.html"));
    let name = r.name;
    write!(html, "<h1>{name}</h1>").unwrap();
    if r.permits(user, Create) {
        html.push_str("<details><summary>New record</summary>");
        editor(&mut html, r, user, None);
        html.push_str("</details>");
    }
    let visible = || r.fields.iter().filter(|f| allows(user, f.read));
    if visible().next().is_some() {
        html.push_str("<form method=get><label>Filter by<select name=field>");
        for f in visible() {
            let selected = if page.field.as_deref() == Some(f.name) {
                " selected"
            } else {
                ""
            };
            write!(html, "<option{selected}>{}</option>", f.name).unwrap();
        }
        let value = escape(page.value.as_deref().unwrap_or_default());
        write!(html,r#"</select></label><label>Exact value<input name=value value="{value}"></label><label>Page size<input type=number min=1 max=100 name=limit value="{}"></label><button>Apply</button><a href="/admin/{name}">Reset</a></form>"#,page.limit()).unwrap();
    }
    html.push_str("<section><table><thead><tr><th>ID</th>");
    for f in visible() {
        write!(html, "<th>{}</th>", f.name).unwrap();
    }
    html.push_str("<th>Actions</th></tr></thead><tbody>");
    for row in records {
        write!(html, "<tr><td>{}</td>", row.id).unwrap();
        for f in visible() {
            write!(
                html,
                "<td dir=auto>{}</td>",
                row.fields
                    .get(f.name)
                    .map_or_else(String::new, |v| escape(v))
            )
            .unwrap();
        }
        html.push_str("<td>");
        if r.permits(user, Update) {
            html.push_str("<details><summary>Edit</summary>");
            editor(&mut html, r, user, Some(row));
            html.push_str("</details>");
        }
        if r.permits(user, Delete) {
            write!(html,r#"<details><summary>Delete</summary><form method=post action="/admin/{name}/{}/delete"><button>Confirm deletion</button></form></details>"#,row.id).unwrap();
        }
        html.push_str("</td></tr>");
    }
    html.push_str("</tbody></table></section>");
    if records.is_empty() {
        html.push_str("<p>No matching records.</p>");
    }
    html.push_str("<nav>");
    if page.offset() > 0 {
        pager(
            &mut html,
            page,
            page.offset().saturating_sub(page.limit()),
            "Previous",
        );
    }
    if more {
        pager(&mut html, page, page.offset() + page.limit(), "Next");
    }
    html.push_str("</nav></main></body></html>");
    Html(html)
}
