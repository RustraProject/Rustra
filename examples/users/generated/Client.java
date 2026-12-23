import java.net.URI;
import java.net.http.*;
import java.time.Duration;

public final class Client {
    private final String base;
    private final HttpClient http = HttpClient.newHttpClient();
    public Client(String base) { this.base = base.replaceFirst("/+$", ""); }
    private HttpResponse<String> call(String method, String path, String query, String body) throws Exception {
        var url = URI.create(base + path + (query.isEmpty() ? "" : "?" + query));
        var request = HttpRequest.newBuilder(url).timeout(Duration.ofSeconds(10));
        if (body != null) request.header("Content-Type","application/json");
        request.method(method, body == null ? HttpRequest.BodyPublishers.noBody() : HttpRequest.BodyPublishers.ofString(body));
        return http.send(request.build(), HttpResponse.BodyHandlers.ofString());
    }
    public HttpResponse<String> list_users(String query) throws Exception { return call("GET", "/users", query, null); }
    public HttpResponse<String> create_user(String json) throws Exception { return call("POST", "/users", "", json); }
    public HttpResponse<String> get_user(long id) throws Exception { return call("GET", "/users/{id}".replace("{id}", Long.toString(id)), "", null); }
}
