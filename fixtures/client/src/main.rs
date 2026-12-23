mod generated {
    include!(env!("RUSTRA_CLIENT_RS"));
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let base = std::env::var("RUSTRA_BASE")?;
    let client = generated::Client::new(&base)?;
    assert_eq!(client.list_users("")?.status(), 200);
    assert_eq!(client.get_user(999)?.status(), 404);
    let json = r#"{"email":"rust@example.test","name":"Rust"}"#;
    assert_eq!(client.create_user(json)?.status(), 201);
    assert_eq!(client.create_user(json)?.status(), 409);
    assert_eq!(client.get_user(1)?.status(), 200);
    Ok(())
}
