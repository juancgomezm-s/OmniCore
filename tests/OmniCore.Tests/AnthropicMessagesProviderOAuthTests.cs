using System.Collections.Concurrent;
using System.Net;
using System.Text;
using OmniCore.Abstractions;
using OmniCore.Domain;
using OmniCore.Models;

namespace OmniCore.Tests;

/// <summary>
/// Tests del camino de cuenta en el adaptador Messages (§2.8 y §7 del plan, grupo 8). El wire se
/// guiona con QueueHandler: sin red, sin login real (CLAUDE.md: priorizar tests deterministas).
/// </summary>
public sealed class AnthropicMessagesProviderOAuthTests
{
    private const string BetaHeader = "oauth-2025-04-20";

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async System.Threading.Tasks.Task Minimal_native_wire_capture_uses_fixture_credentials_and_preserves_OmniCore_identity(bool useOAuth)
    {
        var handler = new ScriptedHandler(_ => Sse(MinimalStream()));
        var provider = CreateProvider(handler, auth: useOAuth ? AuthConfig.OAuth("fixture-account") : AuthConfig.ApiKey("fixture-key"),
            secrets: new FixedSecrets("fixture-api-key"), oauth: useOAuth ? new FakeCredentialSource(Bearer()) : null,
            options: new AnthropicProviderOptions { OAuthUserAgentTemplate = "omnicore/{version}", ClientVersion = "fixture" });
        var input = Request("claude-sonnet-5-5");
        var request = new ModelRequest(input.Model, input.Messages, "You are OmniCore.", [], ToolChoice.Auto(), null, null, null, null);
        await Collect(provider.StreamAsync(request, TestContext.Current.CancellationToken));
        var sent = Assert.Single(handler.Requests);
        using var body = System.Text.Json.JsonDocument.Parse(sent.Body);
        Assert.Equal(useOAuth, sent.Headers.ContainsKey("Authorization"));
        Assert.Equal(!useOAuth, sent.Headers.ContainsKey("x-api-key"));
        Assert.DoesNotContain("Claude Code", sent.Body);
        Assert.False(sent.Headers.ContainsKey("x-app"));
        if (useOAuth) Assert.Equal("omnicore/fixture", sent.Headers["User-Agent"]);
        if (Environment.GetEnvironmentVariable("OMNICORE_WIRE_SNAPSHOT_DIR") is not { Length: > 0 } output) return;
        var allowed = new HashSet<string>(["accept", "anthropic-version", "anthropic-beta",
            "anthropic-dangerous-direct-browser-access", "x-anthropic-additional-protection", "x-account-uuid",
            "user-agent", "x-app", "content-type"], StringComparer.OrdinalIgnoreCase);
        var capture = new { method = "POST", url = sent.Url,
            headers = sent.Headers.Where(pair => allowed.Contains(pair.Key)).ToDictionary(pair => pair.Key.ToLowerInvariant(), pair => pair.Value),
            authentication = new { bearer = sent.Headers.ContainsKey("Authorization"), apiKey = sent.Headers.ContainsKey("x-api-key"), fixtureOnly = true },
            body = body.RootElement };
        Directory.CreateDirectory(output);
        File.WriteAllText(Path.Combine(output, useOAuth ? "omnicore-oauth.json" : "omnicore-api-key.json"),
            System.Text.Json.JsonSerializer.Serialize(capture, new System.Text.Json.JsonSerializerOptions { WriteIndented = true }));
    }

    [Fact]
    public void Minimal_hola_contract_can_be_compared_with_the_Pi_fixture_capture()
    {
        var input = Request("claude-sonnet-5-5");
        var request = new ModelRequest(input.Model, input.Messages, "You are OmniCore.", [], ToolChoice.Auto(), null, null, null, null);
        var body = AnthropicMessagesProvider.BuildBody(request, new AnthropicProviderOptions());
        using var json = System.Text.Json.JsonDocument.Parse(body);
        Assert.Equal("hola", json.RootElement.GetProperty("messages")[0].GetProperty("content")[0].GetProperty("text").GetString());
        Assert.Equal("You are OmniCore.", json.RootElement.GetProperty("system")[0].GetProperty("text").GetString());
        if (Environment.GetEnvironmentVariable("OMNICORE_WIRE_SNAPSHOT_DIR") is { Length: > 0 } output)
        {
            Directory.CreateDirectory(output);
            File.WriteAllText(Path.Combine(output, "omnicore-hola.json"), body);
        }
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async System.Threading.Tasks.Task Hello_request_keeps_system_instructions_in_the_native_body(bool useOAuth)
    {
        var handler = new ScriptedHandler(_ => Sse(MinimalStream()));
        var provider = CreateProvider(handler, auth: useOAuth ? AuthConfig.OAuth("fixture-account") : AuthConfig.ApiKey("fixture-key"),
            secrets: new FixedSecrets("fixture-api-key"), oauth: useOAuth ? new FakeCredentialSource(Bearer()) : null);
        var request = new ModelRequest(Request("claude-sonnet-5-5").Model,
            [new(MessageRole.System, [new TextBlock("Keep the user's permissions."), new TextBlock("")]),
             new(MessageRole.User, [new TextBlock("hola")])], "You are OmniCore.", [], ToolChoice.Auto(), null, null, new CacheHints(4, "automatic"), null);
        await Collect(provider.StreamAsync(request, TestContext.Current.CancellationToken));
        using var json = System.Text.Json.JsonDocument.Parse(Assert.Single(handler.Requests).Body);
        var body = json.RootElement;
        Assert.Equal("claude-sonnet-5-5", body.GetProperty("model").GetString());
        Assert.Equal(2048, body.GetProperty("max_tokens").GetInt32());
        Assert.Equal(new[] { "You are OmniCore.", "Keep the user's permissions." },
            body.GetProperty("system").EnumerateArray().Select(block => block.GetProperty("text").GetString()).ToArray());
        Assert.Single(body.GetProperty("system").EnumerateArray(), block => block.TryGetProperty("cache_control", out _));
        var message = Assert.Single(body.GetProperty("messages").EnumerateArray());
        Assert.Equal("user", message.GetProperty("role").GetString());
        Assert.Equal("hola", message.GetProperty("content")[0].GetProperty("text").GetString());
        Assert.False(body.TryGetProperty("tools", out _));
        Assert.True(body.GetProperty("stream").GetBoolean());
    }

    [Fact]
    public async System.Threading.Tasks.Task Missing_configured_account_source_fails_before_HTTP()
    {
        var handler = new ScriptedHandler(_ => Sse(MinimalStream()));
        var provider = CreateProvider(handler, auth: AuthConfig.OAuth("missing-source"));
        var failure = await Assert.ThrowsAsync<ModelProviderException>(() => Collect(provider.StreamAsync(Request(), TestContext.Current.CancellationToken)));
        Assert.Equal("AuthenticationFailed", failure.Kind);
        Assert.Empty(handler.Requests);
    }

    [Fact]
    public async System.Threading.Tasks.Task A_subscriber_request_uses_the_beta_SDK_transport_without_client_specific_headers()
    {
        var handler = new ScriptedHandler(_ => Sse(MinimalStream()));
        var oauth = new FakeCredentialSource(new ClaudeOAuthBearer("at-live", "acc-1",
            ["user:profile", "user:inference"]));
        var provider = CreateProvider(handler, oauth: oauth);

        await Collect(provider.StreamAsync(Request(), TestContext.Current.CancellationToken));

        var sent = Assert.Single(handler.Requests);
        Assert.Equal("https://api.example.test/v1/messages?beta=true", sent.Url);
        var headers = sent.Headers;
        Assert.Equal("Bearer at-live", headers["Authorization"]);
        Assert.Equal(BetaHeader, headers["anthropic-beta"]);
        Assert.Equal("application/json", headers["Accept"]);
        Assert.False(headers.ContainsKey("x-anthropic-additional-protection"));
        Assert.False(headers.ContainsKey("x-account-uuid"));
        Assert.False(headers.ContainsKey("x-api-key"), "el camino de cuenta no manda API key");
    }

    [Fact]
    public async System.Threading.Tasks.Task An_api_key_request_still_carries_x_api_key_and_no_bearer()
    {
        // Regresion: el camino API key (ADR-0011 §3) sigue igual despues de anadirle el de cuenta.
        var handler = new ScriptedHandler(_ => Sse(MinimalStream()));
        var provider = CreateProvider(handler, auth: AuthConfig.ApiKey("anthropic-key"),
            secrets: new FixedSecrets("sk-secret"));

        await Collect(provider.StreamAsync(Request(), TestContext.Current.CancellationToken));

        var headers = Assert.Single(handler.Requests).Headers;
        Assert.Equal("sk-secret", headers["x-api-key"]);
        Assert.False(headers.ContainsKey("Authorization"));
        Assert.False(headers.ContainsKey("anthropic-beta"));
    }

    [Fact]
    public async System.Threading.Tasks.Task The_user_agent_comes_from_the_identity_with_the_version_filled()
    {
        var handler = new ScriptedHandler(_ => Sse(MinimalStream()));
        var provider = CreateProvider(handler,
            oauth: new FakeCredentialSource(Bearer()),
            options: new AnthropicProviderOptions
            {
                OAuthUserAgentTemplate = "claude-cli/{version} (external, cli)",
                ClientVersion = "9.9.9",
            });

        await Collect(provider.StreamAsync(Request(), TestContext.Current.CancellationToken));

        Assert.Equal("claude-cli/9.9.9 (external, cli)", Assert.Single(handler.Requests).Headers["User-Agent"]);
    }

    [Fact]
    public async System.Threading.Tasks.Task A_401_forces_one_refresh_and_retries_once()
    {
        var handler = new ScriptedHandler(
            _ => Error(HttpStatusCode.Unauthorized, "token expirado"),
            _ => Sse(MinimalStream()));
        var oauth = new FakeCredentialSource(Bearer("at-old"), Bearer("at-new"));

        var provider = CreateProvider(handler, oauth: oauth);
        var events = await Collect(provider.StreamAsync(Request(), TestContext.Current.CancellationToken));

        Assert.IsType<ResponseCompleted>(events[^1]);
        Assert.Equal(2, handler.Requests.Count);
        Assert.Equal("Bearer at-old", handler.Requests[0].Headers["Authorization"]);
        Assert.Equal("Bearer at-new", handler.Requests[1].Headers["Authorization"]);
        Assert.Equal(1, oauth.ForceRefreshCalls);
    }

    [Fact]
    public async System.Threading.Tasks.Task A_429_preserves_the_rejection_without_refreshing_credentials_or_changing_identity()
    {
        var handler = new ScriptedHandler(_ => new HttpResponseMessage(HttpStatusCode.TooManyRequests)
        {
            Content = new StringContent("{\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Error\"}}", Encoding.UTF8, "application/json"),
            Headers = { { "request-id", "req_fixture_429" } },
        });
        var oauth = new FakeCredentialSource(Bearer("fixture-current"), Bearer("fixture-refreshed"));
        var provider = CreateProvider(handler, oauth: oauth, options: new AnthropicProviderOptions
        {
            OAuthUserAgentTemplate = "omnicore/{version}", ClientVersion = "fixture",
            Resilience = new OpenAiProviderOptions { MaxRetries = 0 },
        });
        var failure = await Assert.ThrowsAsync<ModelProviderException>(() =>
            Collect(provider.StreamAsync(Request(), TestContext.Current.CancellationToken)));
        Assert.Equal(429, failure.StatusCode);
        Assert.Equal("rate_limit_error", failure.ResponseDetails!.ErrorType);
        Assert.Equal("req_fixture_429", failure.ResponseDetails.RequestId);
        Assert.Null(failure.ResponseDetails.RetryAfterUtc);
        Assert.Equal(1, oauth.GetCalls);
        Assert.Equal(0, oauth.ForceRefreshCalls);
        var sent = Assert.Single(handler.Requests);
        Assert.Equal("Bearer fixture-current", sent.Headers["Authorization"]);
        Assert.Equal("omnicore/fixture", sent.Headers["User-Agent"]);
        Assert.DoesNotContain("Claude Code", sent.Body);
    }

    [Fact]
    public async System.Threading.Tasks.Task A_second_401_surfaces_as_AuthenticationFailed()
    {
        var handler = new ScriptedHandler(
            _ => Error(HttpStatusCode.Unauthorized, "no"),
            _ => Error(HttpStatusCode.Unauthorized, "tampoco"));
        var oauth = new FakeCredentialSource(Bearer(), Bearer("at-second"));
        var provider = CreateProvider(handler, oauth: oauth);

        var ex = await Assert.ThrowsAsync<ModelProviderException>(() =>
            Collect(provider.StreamAsync(Request(), TestContext.Current.CancellationToken)));

        Assert.Equal("AuthenticationFailed", ex.Kind);
        // Un solo refuerzo forzado: el segundo 401 ya no vuelve a refrescar, o un token muerto
        // generaria una tormenta de RPC contra el endpoint.
        Assert.Equal(1, oauth.ForceRefreshCalls);
        Assert.Equal(2, handler.Requests.Count);
    }

    [Fact]
    public async System.Threading.Tasks.Task A_dead_session_does_not_retry_at_all()
    {
        // ForceRefresh devuelve null cuando la sesion ya no es recuperable (logout, token muerto):
        // reintentar gastaria un request para nada y taparia el mensaje de "vuelve a loguearte".
        var handler = new ScriptedHandler(
            _ => Error(HttpStatusCode.Unauthorized, "no"),
            _ => Sse(MinimalStream()));
        var oauth = new FakeCredentialSource(Bearer()) { Recoverable = false };
        var provider = CreateProvider(handler, oauth: oauth);

        var ex = await Assert.ThrowsAsync<ModelProviderException>(() =>
            Collect(provider.StreamAsync(Request(), TestContext.Current.CancellationToken)));

        Assert.Equal("AuthenticationFailed", ex.Kind);
        Assert.Single(handler.Requests);
    }

    [Fact]
    public async System.Threading.Tasks.Task No_session_fails_before_touching_the_network()
    {
        var handler = new ScriptedHandler(_ => Sse(MinimalStream()));
        var provider = CreateProvider(handler, oauth: new FakeCredentialSource());

        var ex = await Assert.ThrowsAsync<ModelProviderException>(() =>
            Collect(provider.StreamAsync(Request(), TestContext.Current.CancellationToken)));

        Assert.Equal("AuthenticationFailed", ex.Kind);
        Assert.Empty(handler.Requests);
    }

    [Fact]
    public async System.Threading.Tasks.Task GetAsync_is_called_once_per_successful_turn()
    {
        var handler = new ScriptedHandler(_ => Sse(MinimalStream()));
        var oauth = new FakeCredentialSource(Bearer());
        var provider = CreateProvider(handler, oauth: oauth);

        await Collect(provider.StreamAsync(Request(), TestContext.Current.CancellationToken));

        Assert.Equal(1, oauth.GetCalls);
    }

    [Fact]
    public async System.Threading.Tasks.Task A_token_without_inference_scope_still_uses_the_bearer_path()
    {
        // Lo que decide la cabecera es la credencial efectiva, no el modelo ni el nombre del
        // provider (INV-007). Un token de solo inferencia sigue siendo Bearer.
        var handler = new ScriptedHandler(_ => Sse(MinimalStream()));
        var provider = CreateProvider(handler,
            oauth: new FakeCredentialSource(new ClaudeOAuthBearer("at", null, ["user:inference"])));

        await Collect(provider.StreamAsync(Request(), TestContext.Current.CancellationToken));

        Assert.Equal("Bearer at", Assert.Single(handler.Requests).Headers["Authorization"]);
    }

    [Fact]
    public void An_oauth_source_on_a_non_oauth_descriptor_is_rejected()
    {
        // Un descriptor API key con fuente OAuth nunca refrescaria nada: el 401 se silenciaria.
        Assert.Throws<ArgumentException>(() => new AnthropicMessagesProvider(
            new ProviderDescriptor("anthropic", ProviderFamily.AnthropicMessages, "https://api.example.test",
                AuthConfig.ApiKey("k"), false, false, true),
            new FixedSecrets("sk"),
            () => new HttpClient(new ScriptedHandler(_ => Sse(MinimalStream())), disposeHandler: false),
            oauth: new FakeCredentialSource(Bearer())));
    }

    [Fact]
    public async System.Threading.Tasks.Task The_beta_header_is_configurable_and_can_be_switched_off()
    {
        var withBeta = new ScriptedHandler(_ => Sse(MinimalStream()));
        await Collect(CreateProvider(withBeta, oauth: new FakeCredentialSource(Bearer()))
            .StreamAsync(Request(), TestContext.Current.CancellationToken));
        Assert.Equal(BetaHeader, Assert.Single(withBeta.Requests).Headers["anthropic-beta"]);

        var withoutBeta = new ScriptedHandler(_ => Sse(MinimalStream()));
        await Collect(CreateProvider(withoutBeta,
                oauth: new FakeCredentialSource(Bearer()),
                options: new AnthropicProviderOptions { OAuthBetaHeader = string.Empty })
            .StreamAsync(Request(), TestContext.Current.CancellationToken));
        Assert.False(Assert.Single(withoutBeta.Requests).Headers.ContainsKey("anthropic-beta"));
        Assert.Equal("https://api.example.test/v1/messages", Assert.Single(withoutBeta.Requests).Url);
    }

    [Fact]
    public async System.Threading.Tasks.Task Client_specific_headers_require_explicit_options()
    {
        var custom = new ScriptedHandler(_ => Sse(MinimalStream()));
        await Collect(CreateProvider(custom,
                oauth: new FakeCredentialSource(Bearer()),
                options: new AnthropicProviderOptions { SendAdditionalProtection = true, SendAccountUuidHeader = true })
            .StreamAsync(Request(), TestContext.Current.CancellationToken));
        var headers = Assert.Single(custom.Requests).Headers;
        Assert.Equal("true", headers["x-anthropic-additional-protection"]);
        Assert.Equal("acc-1", headers["x-account-uuid"]);
    }

    // ---- Ayudas ---------------------------------------------------------------------------

    private static AnthropicMessagesProvider CreateProvider(
        HttpMessageHandler handler,
        AuthConfig? auth = null,
        ISecretProvider? secrets = null,
        AnthropicProviderOptions? options = null,
        IClaudeOAuthCredentialSource? oauth = null) =>
        new(new ProviderDescriptor("anthropic", ProviderFamily.AnthropicMessages, "https://api.example.test",
            auth ?? (oauth is null ? AuthConfig.None() : new AuthConfig(AuthKind.OAuth, "anthropic-oauth")),
            false, false, true), secrets ?? new FixedSecrets(""),
            () => new HttpClient(handler, disposeHandler: false), options, oauth);

    private static ClaudeOAuthBearer Bearer(string access = "at-live") =>
        new(access, "acc-1", ["user:profile", "user:inference"]);

    private static ModelRequest Request(string model = "model-a") =>
        new(new ModelSelection(new ModelIdValue(model), 4096, ToolMode.Direct, null, maxOutputTokens: 2048),
            [new ModelMessage(MessageRole.User, [new TextBlock("hola")])], null, [],
            ToolChoice.Auto(), null, null, null, null);

    private static HttpResponseMessage Sse(string body) => new(HttpStatusCode.OK)
    {
        Content = new StringContent(body, Encoding.UTF8, "text/event-stream"),
    };

    private static HttpResponseMessage Error(HttpStatusCode status, string message) => new(status)
    {
        Content = new StringContent(
            "{\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"" + message + "\"}}",
            Encoding.UTF8, "application/json"),
    };

    private static string MinimalStream(string stop = "end_turn") =>
        "event: message_start\n"
        + "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"role\":\"assistant\",\"model\":\"m\","
        + "\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}}\n\n"
        + "event: content_block_delta\n"
        + "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hola\"}}\n\n"
        + "event: message_delta\n"
        + "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"" + stop + "\",\"usage\":{\"output_tokens\":1}}}\n\n"
        + "event: message_stop\n"
        + "data: {\"type\":\"message_stop\"}\n\n";

    private static async System.Threading.Tasks.Task<List<ModelStreamEvent>> Collect(
        IAsyncEnumerable<ModelStreamEvent> stream)
    {
        var result = new List<ModelStreamEvent>();
        await foreach (var item in stream) result.Add(item);
        return result;
    }

    private sealed record SentRequest(string Url, Dictionary<string, string> Headers, string Body);

    private sealed class ScriptedHandler(params Func<HttpRequestMessage, HttpResponseMessage>[] responses) : HttpMessageHandler
    {
        private readonly ConcurrentQueue<Func<HttpRequestMessage, HttpResponseMessage>> _queue = new(responses);

        public List<SentRequest> Requests { get; } = [];

        protected override async System.Threading.Tasks.Task<HttpResponseMessage> SendAsync(
            HttpRequestMessage request, CancellationToken cancellationToken)
        {
            // Un valor de cabecera multivalor segun RFC 7230 (producto + comentario) se Une con
            // espacio, que es como lo ve el servidor; unir con coma inventaba un separador.
            var headers = request.Headers.ToDictionary(h => h.Key, h => string.Join(" ", h.Value),
                StringComparer.OrdinalIgnoreCase);
            if (request.Content is { } content)
                foreach (var header in content.Headers) headers[header.Key] = string.Join(" ", header.Value);
            Requests.Add(new SentRequest(request.RequestUri!.ToString(), headers,
                await request.Content!.ReadAsStringAsync(cancellationToken)));
            return _queue.TryDequeue(out var next)
                ? next(request)
                : throw new InvalidOperationException("No queda ninguna respuesta guionada.");
        }
    }

    private sealed class FixedSecrets(string value) : ISecretProvider
    {
        public Secret GetSecret(string secretRef, CancellationToken cancellationToken) => Secret.Of(value);
    }

    /// <summary>Fuente de credencial guionada: devuelve una lista fija y cuenta las llamadas.</summary>
    private sealed class FakeCredentialSource(params ClaudeOAuthBearer[] sequence) : IClaudeOAuthCredentialSource
    {
        private readonly ClaudeOAuthBearer[] _sequence = sequence.Length > 0
            ? sequence
            : [null!];

        private int _next;

        public int GetCalls { get; private set; }

        public int ForceRefreshCalls { get; private set; }

        /// <summary>false simula la sesion muerta: el refresco ya no es posible.</summary>
        public bool Recoverable { get; init; } = true;

        public ValueTask<ClaudeOAuthBearer?> GetAsync(CancellationToken cancellationToken)
        {
            cancellationToken.ThrowIfCancellationRequested();
            GetCalls++;
            return ValueTask.FromResult(Pick());
        }

        public ValueTask<ClaudeOAuthBearer?> ForceRefreshAsync(CancellationToken cancellationToken)
        {
            cancellationToken.ThrowIfCancellationRequested();
            ForceRefreshCalls++;
            return ValueTask.FromResult(Recoverable ? Pick() : null);
        }

        private ClaudeOAuthBearer? Pick()
        {
            var index = _next;
            _next = Math.Min(index + 1, _sequence.Length - 1);
            return _sequence[index];
        }
    }
}
