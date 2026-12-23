public class Smoke {
    public static void main(String[] args) throws Exception {
        var client = new Client(args[0]);
        var json = "{\"email\":\"java@example.test\",\"name\":\"Java\"}";
        if (client.list_users("").statusCode() != 200
            || client.get_user(999).statusCode() != 404
            || client.create_user(json).statusCode() != 201
            || client.create_user(json).statusCode() != 409
            || client.get_user(1).statusCode() != 200) {
            throw new IllegalStateException("Unexpected API response");
        }
    }
}
