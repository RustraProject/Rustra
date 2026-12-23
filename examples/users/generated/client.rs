pub struct Client {
    base: String,
    http: reqwest::blocking::Client,
}

impl Client {
    pub fn new(base: &str) -> reqwest::Result<Self> {
        let http = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()?;
        Ok(Self { base: base.trim_end_matches('/').to_owned(), http })
    }
    fn url(&self, path: &str, query: &str) -> String {
        if query.is_empty() { format!("{}{path}",self.base) }
        else { format!("{}{path}?{query}",self.base) }
    }
    pub fn list_users(&self, query: &str) -> reqwest::Result<reqwest::blocking::Response> {
        let url = self.url(&format!("/users"), query);
        self.http.get(url).send()
    }
    pub fn create_user(&self, json: &str) -> reqwest::Result<reqwest::blocking::Response> {
        let url = self.url(&format!("/users"), "");
        self.http.post(url).header("content-type","application/json").body(json.to_owned()).send()
    }
    pub fn get_user(&self, id: i64) -> reqwest::Result<reqwest::blocking::Response> {
        let url = self.url(&format!("/users/{id}"), "");
        self.http.get(url).send()
    }
}
