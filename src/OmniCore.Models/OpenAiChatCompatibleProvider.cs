namespace OmniCore.Models;

using System.Collections.Generic;
using System.Globalization;
using System.Net;
using System.Runtime.CompilerServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using OmniCore.Abstractions;
using OmniCore.Domain;

/// <summary>Opciones de resiliencia para un endpoint Chat Completions.</summary>
public sealed class OpenAiProviderOptions
{
    public int CircuitFailureThreshold { get; init; } = 5;
    public int MaxRetries { get; init; } = 2;
    public TimeSpan CircuitCooldown { get; init; } = TimeSpan.FromSeconds(30);
    public TimeSpan BaseRetryDelay { get; init; } = TimeSpan.FromMilliseconds(250);
    public TimeSpan MaxRetryDelay { get; init; } = TimeSpan.FromSeconds(30);
    public Func<TimeSpan, CancellationToken, ValueTask> DelayAsync { get; init; } = TaskDelay;
    public Func<DateTimeOffset> UtcNow { get; init; } = static () => DateTimeOffset.UtcNow;
    public Func<double> Jitter { get; init; } = static () => Random.Shared.NextDouble();
    public ProviderResilienceCatalog? CircuitCatalog { get; init; }
    public bool LimitAutomaticLocalReasoning { get; init; }

    private static ValueTask TaskDelay(TimeSpan delay, CancellationToken cancellationToken) =>
        new(System.Threading.Tasks.Task.Delay(delay, cancellationToken));
}

/// <summary>
/// Adaptador nativo de la familia OpenAI Chat Completions. El transporte consume SSE de forma
/// incremental y usa DTOs generados por System.Text.Json; los campos no modelados se conservan
/// en ProviderState para replay exclusivo en el mismo modelo/familia.
/// </summary>
public sealed class OpenAiChatCompatibleProvider : IModelProvider, IModelRequestAttemptBound
{
    public const string LlamaCppProfileName = "llamaCpp";
    private readonly ProviderDescriptor _descriptor;
    private readonly ISecretProvider _secrets;
    private readonly Func<HttpClient> _httpFactory;
    private readonly OpenAiProviderOptions _options;
    private readonly ProviderResilience _resilience;
    private bool? _detectedLlamaCpp;

    public OpenAiChatCompatibleProvider(ProviderDescriptor descriptor, ISecretProvider secrets)
        : this(descriptor, secrets, static () => new HttpClient(), null, null) { }

    public OpenAiChatCompatibleProvider(ProviderDescriptor descriptor, ISecretProvider secrets,
        Func<HttpClient> httpFactory)
        : this(descriptor, secrets, httpFactory, null, null) { }

    public OpenAiChatCompatibleProvider(ProviderDescriptor descriptor, ISecretProvider secrets,
        Func<HttpClient> httpFactory, OpenAiProviderOptions? options)
        : this(descriptor, secrets, httpFactory, options, null) { }

    public OpenAiChatCompatibleProvider(ProviderDescriptor descriptor, ISecretProvider secrets,
        Func<HttpClient> httpFactory, OpenAiProviderOptions? options, string? providerKey)
    {
        _descriptor = descriptor;
        _secrets = secrets;
        _httpFactory = httpFactory;
        _options = options ?? new OpenAiProviderOptions();
        ProviderKey = providerKey ?? descriptor.Id;
        _resilience = _options.CircuitCatalog?.Acquire(ProviderKey, _options)
            ?? new ProviderResilience(_options, ProviderKey);
    }

    public string ProviderKey { get; }
    public long? MaximumGenerationRequestAttempts => _resilience.MaximumGenerationRequestAttempts;
    public ProviderCapabilities Capabilities => ProviderCapabilities.Local();
    public bool UsesLlamaCppDialect => _descriptor.Profile == LlamaCppProfileName || _detectedLlamaCpp == true;

    /// <summary>Agrega el stream para los consumidores síncronos heredados.</summary>
    public ModelResponse Complete(ModelRequest request, CancellationToken cancellationToken)
    {
        var enumerator = StreamAsync(request, cancellationToken).GetAsyncEnumerator(cancellationToken);
        try
        {
            ModelResponse? response = null;
            while (enumerator.MoveNextAsync().AsTask().GetAwaiter().GetResult())
                if (enumerator.Current is ResponseCompleted completed) response = completed.Response;
            return response ?? throw new ModelProviderException("ProviderUnavailable", "El stream terminó sin una respuesta completa.");
        }
        finally { enumerator.DisposeAsync().AsTask().GetAwaiter().GetResult(); }
    }

    public async IAsyncEnumerable<ModelStreamEvent> StreamAsync(ModelRequest request,
        [EnumeratorCancellation] CancellationToken cancellationToken = default)
    {
        var wireNames = ToolNameWireMap.ForRequest(request, 64);
        var halfOpenProbe = _resilience.EnterCircuit();
        HttpResponseMessage response;
        HttpClient http;
        try
        {
            if ((_options.LimitAutomaticLocalReasoning || request.FinalAnswerOnly) && _descriptor.BillingMode == BillingMode.Local
                && _descriptor.LocalHost is { Declared: true } && _descriptor.Profile is null
                && request.Reasoning is null && request.Model.Reasoning is null
                && _detectedLlamaCpp is null)
                _detectedLlamaCpp = await DetectLlamaCppAsync(cancellationToken).ConfigureAwait(false);
            (response, http) = await SendWithRetryAsync(BuildBody(request), cancellationToken).ConfigureAwait(false);
            if (_descriptor.BillingMode == BillingMode.Local
                && _descriptor.Profile is null && AdvertisesLlamaCpp(response, ChatCompletionsUrl))
                _detectedLlamaCpp = true;
        }
        catch
        {
            _resilience.AbandonProbe(halfOpenProbe);
            throw;
        }
        var completed = false;
        try
        {
            yield return new ResponseStarted(0);
            await foreach (var item in ReadSseAsync(response, request, cancellationToken).ConfigureAwait(false))
            {
                if (item is ResponseCompleted) { completed = true; _resilience.MarkSuccess(); }
                yield return wireNames.Restore(item);
            }
            if (!completed) throw new ModelProviderException("ProviderUnavailable", "El stream terminó sin completar la respuesta.");
        }
        finally
        {
            response.Dispose();
            http.Dispose();
            if (!completed)
            {
                if (cancellationToken.IsCancellationRequested) _resilience.AbandonProbe(halfOpenProbe);
                else _resilience.MarkFailure();
            }
        }
    }

    private System.Threading.Tasks.Task<(HttpResponseMessage Response, HttpClient Client)> SendWithRetryAsync(
        string requestJson, CancellationToken cancellationToken) =>
        _resilience.SendWithRetryAsync(_httpFactory, () => CreateHttpRequest(requestJson, cancellationToken),
            ErrorFromBody, IsRetryableStatus, cancellationToken);

    public static ModelResponse ParseChatCompletion(string json)
    {
        ChatCompletionResponse response;
        try
        {
            response = JsonSerializer.Deserialize(json, OpenAiJsonContext.Default.ChatCompletionResponse)
                ?? throw new ModelProviderException("ProviderError", "Respuesta JSON vacía o inválida.");
        }
        catch (JsonException ex) { throw new ModelProviderException("ProviderError", "Respuesta JSON inválida: " + ex.Message, null, ex); }
        return ToModelResponse(response, "", "");
    }

    internal static ModelResponse ParseChatCompletion(string json, ModelRequest request)
    {
        var response = ParseChatCompletion(json);
        var wireNames = ToolNameWireMap.ForRequest(request, 64);
        return response with
        {
            Content = response.Content.Select(block => block is ToolCallBlock call
                ? (ContentBlock)(call with { ToolName = wireNames.ToCanonical(call.ToolName) }) : block).ToArray(),
        };
    }

    private async IAsyncEnumerable<ModelStreamEvent> ReadSseAsync(HttpResponseMessage response,
        ModelRequest request, [EnumeratorCancellation] CancellationToken cancellationToken)
    {
        var text = new StringBuilder();
        var reasoning = new StringBuilder();
        string? reasoningField = null;
        var tools = new SortedDictionary<int, ToolAccumulator>();
        var opaqueFields = new Dictionary<string, JsonElement>(StringComparer.Ordinal);
        var usage = new TokenUsage(0, 0, 0, 0, 0);
        var usageFields = TokenUsageFields.None;
        var stop = StopReason.EndTurn;
        var sawChunk = false;
        var sawChoice = false;
        var sawTerminal = false;
        var sawFinishReason = false;
        await using var stream = await response.Content.ReadAsStreamAsync(cancellationToken).ConfigureAwait(false);
        using var reader = new StreamReader(stream, Encoding.UTF8, true, 1024, leaveOpen: true);
        var data = new StringBuilder();
        while (true)
        {
            cancellationToken.ThrowIfCancellationRequested();
            var line = await ReadSseLineAsync(reader, cancellationToken).ConfigureAwait(false);
            if (line is null && data.Length == 0) break;
            if (string.IsNullOrEmpty(line))
            {
                if (data.Length == 0) continue;
                var payload = data.ToString().TrimEnd('\n'); data.Clear();
                if (payload == "[DONE]") { sawTerminal = true; break; }
                var chunk = DeserializeChunk(payload);
                if (chunk is null) continue;
                sawChunk = true;
                if (chunk.Usage is { Fields: not TokenUsageFields.None } reported)
                {
                    usageFields |= reported.Fields;
                    usage = new TokenUsage(reported.PromptTokens ?? usage.Input,
                        reported.CompletionTokens ?? usage.Output, 0, 0, 0);
                    yield return new UsageUpdated(usage);
                }
                foreach (var choice in chunk.Choices ?? [])
                {
                    // This adapter requests one completion. Never merge another
                    // choice's text, tool calls or finish reason into choice zero.
                    if (choice.Index != 0) continue;
                    sawChoice = true;
                    if (choice.Delta is not null)
                    {
                        if (!string.IsNullOrEmpty(choice.Delta.Content))
                        {
                            text.Append(choice.Delta.Content);
                            yield return new TextDelta(0, choice.Delta.Content);
                        }
                        if (FindReasoning(choice.Delta.ReasoningContent, choice.Delta.Extra) is { } thought)
                        {
                            reasoningField ??= thought.Field;
                            reasoning.Append(thought.Text);
                            yield return new ReasoningDelta(1, thought.Text);
                        }
                        foreach (var delta in choice.Delta.ToolCalls ?? [])
                        {
                            if (!tools.TryGetValue(delta.Index, out var tool))
                            {
                                tool = new ToolAccumulator(delta.Index);
                                tools.Add(delta.Index, tool);
                            }
                            tool.Id ??= delta.Id;
                            tool.Name.Append(delta.Function?.Name);
                            var args = delta.Function?.Arguments;
                            tool.Arguments.Append(args);
                            if (!string.IsNullOrEmpty(args)) yield return new ToolArgumentsDelta(100 + delta.Index, args);
                        }
                        foreach (var (key, value) in choice.Delta.Extra ?? [])
                            if (!IsReasoningAlias(key, value)) opaqueFields[key] = value.Clone();
                    }
                    if (!string.IsNullOrEmpty(choice.FinishReason))
                    { sawTerminal = true; sawFinishReason = true; stop = MapFinishReason(choice.FinishReason); }
                }
                continue;
            }
            if (line.StartsWith("data:", StringComparison.Ordinal))
            {
                if (data.Length > 0) data.Append('\n');
                data.Append(line.AsSpan(5).TrimStart());
            }
        }
        if (!sawChunk || !sawChoice) throw new ModelProviderException("ProviderUnavailable", "El servidor cerró el stream sin enviar una respuesta.");
        if (!sawTerminal) throw new ModelProviderException("ProviderUnavailable", "El servidor interrumpió la respuesta antes de indicar que había terminado.");
        if (tools.Count > 0 && !sawFinishReason)
            throw new ModelProviderException("ProviderUnavailable", "Tool call stream ended without finish_reason.");
        if (stop == StopReason.ToolUse && tools.Count == 0)
            throw new ModelProviderException("ProviderError", "Tool finish_reason without a tool call.");
        var content = new List<ContentBlock>();
        if (reasoningField is not null)
        {
            var reasoningText = reasoning.ToString();
            var block = new ReasoningBlock(reasoningText, ReasoningVisibility.Full, null);
            content.Add(block);
            opaqueFields[reasoningField] = JsonSerializer.SerializeToElement(reasoningText, OpenAiJsonContext.Default.String);
            yield return new BlockCompleted(1, block);
        }
        if (text.Length > 0)
        {
            var block = new TextBlock(text.ToString());
            content.Add(block);
            yield return new BlockCompleted(0, block);
        }
        foreach (var tool in tools.Values)
        {
            var block = new ToolCallBlock(ToolCallId.New(), tool.Id, tool.Name.ToString(), tool.Arguments.Length == 0 ? "{}" : tool.Arguments.ToString());
            content.Add(block);
            yield return new BlockCompleted(100 + tool.Index, block);
        }
        if (tools.Count > 0 && stop == StopReason.EndTurn) stop = StopReason.ToolUse;
        var state = opaqueFields.Count == 0 ? null : new ProviderState("openai.chat.ProviderOpaque/" + request.Model.Model,
            JsonSerializer.Serialize(opaqueFields, OpenAiJsonContext.Default.DictionaryStringJsonElement));
        var finalResponse = new ModelResponse(content, stop, usage, state,
            new ProviderMetadata(response.Headers.TryGetValues("x-request-id", out var ids) ? ids.FirstOrDefault() ?? "" : "",
                request.Model.Model.ToString(), null), usageFields);
        yield return new ResponseCompleted(finalResponse);
    }

    private static async System.Threading.Tasks.Task<string?> ReadSseLineAsync(StreamReader reader, CancellationToken cancellationToken)
    {
        try { return await reader.ReadLineAsync(cancellationToken).ConfigureAwait(false); }
        catch (Exception ex) when (ex is IOException or HttpRequestException)
        { throw new ModelProviderException("ProviderUnavailable", ex.Message, null, ex); }
    }

    private static ChatChunk? DeserializeChunk(string payload)
    {
        try { return JsonSerializer.Deserialize(payload, OpenAiJsonContext.Default.ChatChunk); }
        catch (JsonException ex) { throw new ModelProviderException("ProviderError", "SSE JSON inválido: " + ex.Message, null, ex); }
    }

    private string ChatCompletionsUrl => _descriptor.BaseUrl.TrimEnd('/') + "/chat/completions";

    private HttpRequestMessage CreateHttpRequest(string requestJson, CancellationToken cancellationToken)
    {
        var request = new HttpRequestMessage(HttpMethod.Post, ChatCompletionsUrl)
        {
            Content = new StringContent(requestJson, Encoding.UTF8, "application/json"),
        };
        ApplyAuthentication(request, cancellationToken);
        return request;
    }

    private void ApplyAuthentication(HttpRequestMessage request, CancellationToken cancellationToken)
    {
        if (_descriptor.Auth.Kind == AuthKind.ApiKey && _descriptor.Auth.SecretRef is not null)
        {
            var secret = _secrets.GetSecret(_descriptor.Auth.SecretRef, cancellationToken);
            request.Headers.Authorization = new System.Net.Http.Headers.AuthenticationHeaderValue("Bearer", secret.Value());
        }
    }

    private async System.Threading.Tasks.Task<bool> DetectLlamaCppAsync(CancellationToken cancellationToken)
    {
        // A successful metadata response from this endpoint may advertise its wire dialect.
        // This is a read and does not enter the generation retry or usage accounting path.
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        deadline.CancelAfter(TimeSpan.FromSeconds(2));
        try
        {
            using var http = _httpFactory();
            var modelsUrl = _descriptor.BaseUrl.TrimEnd('/') + "/models";
            using var probe = new HttpRequestMessage(HttpMethod.Get, modelsUrl);
            ApplyAuthentication(probe, deadline.Token);
            using var response = await http.SendAsync(probe, HttpCompletionOption.ResponseHeadersRead, deadline.Token).ConfigureAwait(false);
            return AdvertisesLlamaCpp(response, modelsUrl);
        }
        catch (HttpRequestException) { return false; }
        catch (OperationCanceledException) when (!cancellationToken.IsCancellationRequested) { return false; }
    }

    private static bool AdvertisesLlamaCpp(HttpResponseMessage response, string expectedUrl) =>
        response.IsSuccessStatusCode && response.Headers.Server.Any(entry => entry.Product?.Name is "llama.cpp" or "ik_llama.cpp")
        && response.RequestMessage?.RequestUri == new Uri(expectedUrl);

    private string BuildBody(ModelRequest request)
    {
        var wireNames = ToolNameWireMap.ForRequest(request, 64);
        var reasoning = request.Reasoning ?? request.Model.Reasoning;
        request.Model.Route?.ReasoningCapability.ValidateRequest(reasoning);
        // Response reasoning_content does not establish a request-side dialect for
        // arbitrary compatible endpoints. Reject rather than invent an extension.
        var llamaCppReasoningOff = UsesLlamaCppDialect
            && reasoning is { Kind: "off", BudgetTokens: null };
        if (reasoning is not null && !llamaCppReasoningOff)
            throw new NotSupportedException("Selected reasoning has no representation in this adapter.");
        var capability = request.Model.Route?.ReasoningCapability;
        var suppressAutomaticThinking = request.FinalAnswerOnly && reasoning is null
            && _descriptor.BillingMode == BillingMode.Local && UsesLlamaCppDialect
            && capability?.Supported != false
            && (capability?.EffortLevels is not { } levels || levels.Contains("off"))
            && request.Tools.Count == 0 && request.ToolChoice.Mode == "none";
        var disableThinking = llamaCppReasoningOff || suppressAutomaticThinking;
        var messages = new List<ChatRequestMessage>();
        if (!string.IsNullOrEmpty(request.Instructions))
            messages.Add(new ChatRequestMessage { Role = "system", Content = JsonSerializer.SerializeToElement(wireNames.ToWireText(request.Instructions), OpenAiJsonContext.Default.String) });
        var serverIds = CollectServerCallIds(request.Messages);
        for (var index = 0; index < request.Messages.Count; index++)
        {
            var message = request.Messages[index];
            if (message.Role == MessageRole.Tool)
            {
                // ExplorerTurn stores each tool result as its own ModelMessage. Coalesce
                // the contiguous response batch before mapping so all tool outputs precede
                // the image-bearing user message, even when several tools returned images.
                var batch = new List<ContentBlock>();
                while (index < request.Messages.Count && request.Messages[index].Role == MessageRole.Tool)
                    batch.AddRange(request.Messages[index++].Content);
                index--;
                messages.AddRange(MapMessage(new ModelMessage(MessageRole.Tool, batch), serverIds, wireNames));
                continue;
            }
            messages.AddRange(MapMessage(message, serverIds, wireNames));
        }

        // ProviderState is the existing durable opaque-continuation carrier: this adapter stores
        // ProviderOpaque message fields here because artifact payload creation belongs to the runtime.
        // Replay is restricted to the exact original model, and credentials are never included.
        if (request.Continuation is { Kind: var kind } continuation &&
            kind == "openai.chat.ProviderOpaque/" + request.Model.Model.ToString())
        {
            try
            {
                var extra = JsonSerializer.Deserialize(continuation.PayloadJson, OpenAiJsonContext.Default.DictionaryStringJsonElement);
                if (extra is not null)
                {
                    var lastAssistant = messages.FindLast(m => m.Role == "assistant");
                    if (lastAssistant is null)
                    {
                        lastAssistant = new ChatRequestMessage { Role = "assistant" };
                        messages.Add(lastAssistant);
                    }
                    foreach (var field in extra) lastAssistant.Extra[field.Key] = field.Value;
                }
            }
            catch (JsonException) { /* invalid opaque state is ignored rather than corrupting the request */ }
        }

        var tools = request.Tools.Select(tool => new ChatRequestTool
        {
            Function = new ChatRequestFunction
            {
                Name = wireNames.ToWire(tool.Name),
                Description = wireNames.ToWireText(tool.Description),
                Parameters = ParseJsonElementOrEmpty(tool.InputSchemaJson),
            },
        }).ToList();
        var dto = new ChatRequestDto
        {
            Model = request.Model.Model.ToString(),
            Messages = messages,
            Tools = tools.Count == 0 ? null : tools,
            Stream = true,
            StreamOptions = _descriptor.BillingMode == BillingMode.Local || _descriptor.LocalHost is not null
                ? new ChatStreamOptions(true) : null,
            MaxTokens = request.Model.MaxOutputTokens,
            ReasoningEffort = disableThinking ? "none" : null,
            ChatTemplateKwargs = disableThinking
                ? new Dictionary<string, bool> { ["enable_thinking"] = false } : null,
            ToolChoice = request.ToolChoice.Mode switch
            {
                "none" => JsonSerializer.SerializeToElement("none", OpenAiJsonContext.Default.String),
                "exact" => JsonSerializer.SerializeToElement(
                    new ChatToolChoice { Type = "function", Function = new ChatToolChoiceFunction { Name = wireNames.ToWire(request.ToolChoice.ToolName ?? "") } },
                    OpenAiJsonContext.Default.ChatToolChoice),
                _ => JsonSerializer.SerializeToElement("auto", OpenAiJsonContext.Default.String),
            },
        };
        return JsonSerializer.Serialize(dto, OpenAiJsonContext.Default.ChatRequestDto);
    }

    private static IEnumerable<ChatRequestMessage> MapMessage(ModelMessage message, Dictionary<string, string> ids,
        ToolNameWireMap wireNames)
    {
        // A ContentBlock is not a conversation turn. Chat Completions expects all
        // calls from one assistant turn together, followed by one result per call.
        var visible = message.Content.Where(block => block is TextBlock or ImageBlock or DocumentBlock).ToArray();
        var calls = message.Content.OfType<ToolCallBlock>().ToArray();
        if (visible.Length > 0 || calls.Length > 0)
        {
            yield return new ChatRequestMessage
            {
                Role = calls.Length > 0 ? "assistant" : Role(message.Role),
                Content = visible.Length > 0 ? EncodeContent(visible) : null,
                ToolCalls = calls.Length == 0 ? null : calls.Select(call => new ChatRequestToolCall
                {
                    Id = ids.GetValueOrDefault(call.Id.ToString(), call.ProviderCallId ?? call.Id.ToString()),
                    Type = "function",
                    Function = new ChatRequestFunctionCall
                    {
                        Name = wireNames.ToWire(call.ToolName), Arguments = call.ArgumentsJson,
                    },
                }).ToList(),
            };
        }
        var toolResults = message.Content.OfType<ToolResultBlock>().ToArray();
        foreach (var result in toolResults)
        {
            var textContent = result.Content.Where(static block => block is TextBlock or DocumentBlock).ToArray();
            yield return new ChatRequestMessage
            {
                Role = "tool", ToolCallId = ids.GetValueOrDefault(result.Id.ToString(), result.Id.ToString()),
                Content = EncodeContent(textContent.Length == 0
                    ? new ContentBlock[] { new TextBlock("Tool returned image content; image follows in a separate user content block.") }
                    : textContent),
            };
        }
        // Keep every native tool response adjacent to its assistant tool-call message.
        // Chat-compatible APIs expect the complete tool batch before the next user turn;
        // place all returned images in one following user message instead of interleaving
        // user content between pending tool results.
        var imageContent = toolResults.SelectMany(result => result.Content.OfType<ImageBlock>()
            .Select(image => (ResultId: result.Id, Image: image))).ToArray();
        if (imageContent.Length > 0)
        {
            var labelled = imageContent.SelectMany(item => new ContentBlock[]
            {
                new TextBlock($"Image content returned by tool call {item.ResultId} follows."), item.Image,
            }).ToArray();
            yield return new ChatRequestMessage { Role = "user", Content = EncodeContent(labelled) };
        }
        // Opaque artifact loading still belongs to ArtifactStore. Do not turn
        // ReasoningBlock or ProviderOpaqueBlock into visible conversation text.
    }

    private static JsonElement EncodeContent(IReadOnlyList<ContentBlock> blocks)
    {
        if (blocks.All(static block => block is TextBlock or DocumentBlock))
            return JsonSerializer.SerializeToElement(string.Concat(blocks.Select(block => block switch
            {
                TextBlock text => text.Text,
                DocumentBlock document => $"[Document: {document.FileName}]\n{document.ExtractedText}",
                _ => "",
            })), OpenAiJsonContext.Default.String);

        var buffer = new System.Buffers.ArrayBufferWriter<byte>();
        using (var writer = new Utf8JsonWriter(buffer))
        {
            writer.WriteStartArray();
            foreach (var block in blocks)
            {
                switch (block)
                {
                    case TextBlock text:
                        writer.WriteStartObject(); writer.WriteString("type", "text"); writer.WriteString("text", text.Text); writer.WriteEndObject();
                        break;
                    case DocumentBlock document:
                        writer.WriteStartObject(); writer.WriteString("type", "text");
                        writer.WriteString("text", $"[Document: {document.FileName}]\n{document.ExtractedText}"); writer.WriteEndObject();
                        break;
                    case ImageBlock image:
                        writer.WriteStartObject(); writer.WriteString("type", "image_url"); writer.WriteStartObject("image_url");
                        writer.WriteString("url", "data:" + image.MediaType + ";base64," + Convert.ToBase64String(image.Bytes.AsSpan()));
                        writer.WriteEndObject(); writer.WriteEndObject();
                        break;
                    default: throw new NotSupportedException("Chat-compatible provider cannot serialize this content block.");
                }
            }
            writer.WriteEndArray();
        }
        using var json = JsonDocument.Parse(buffer.WrittenMemory);
        return json.RootElement.Clone();
    }

    private static Dictionary<string, string> CollectServerCallIds(IReadOnlyList<ModelMessage> messages)
    {
        var ids = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var call in messages.SelectMany(m => m.Content).OfType<ToolCallBlock>())
            ids[call.Id.ToString()] = string.IsNullOrEmpty(call.ProviderCallId) ? call.Id.ToString() : call.ProviderCallId!;
        return ids;
    }

    private static ModelResponse ToModelResponse(ChatCompletionResponse response, string model, string requestId)
    {
        var content = new List<ContentBlock>();
        var choice = response.Choices?.FirstOrDefault();
        var message = choice?.Message;
        var thought = FindReasoning(message?.ReasoningContent, message?.Extra);
        if (message is not null)
        {
            if (thought is { } reasoning) content.Add(new ReasoningBlock(reasoning.Text, ReasoningVisibility.Full, null));
            if (!string.IsNullOrEmpty(message.Content)) content.Add(new TextBlock(message.Content));
            foreach (var tool in message.ToolCalls ?? [])
                content.Add(new ToolCallBlock(ToolCallId.New(), tool.Id, tool.Function?.Name ?? "", tool.Function?.Arguments ?? "{}"));
        }
        var usage = new TokenUsage(response.Usage?.PromptTokens ?? 0, response.Usage?.CompletionTokens ?? 0, 0, 0, 0);
        var opaque = new Dictionary<string, JsonElement>(StringComparer.Ordinal);
        foreach (var (key, value) in message?.Extra ?? [])
            if (!IsReasoningAlias(key, value)) opaque[key] = value;
        if (thought is { } completeThought)
            opaque[completeThought.Field] = JsonSerializer.SerializeToElement(completeThought.Text, OpenAiJsonContext.Default.String);
        var state = opaque.Count == 0 ? null :
            new ProviderState("openai.chat.ProviderOpaque/" + (string.IsNullOrEmpty(model) ? response.Model ?? "" : model),
                JsonSerializer.Serialize(opaque, OpenAiJsonContext.Default.DictionaryStringJsonElement));
        return new ModelResponse(content, MapFinishReason(choice?.FinishReason), usage, state,
            new ProviderMetadata(requestId, response.Model ?? model, null), response.Usage?.Fields ?? TokenUsageFields.None);
    }

    private static (string Field, string Text)? FindReasoning(string? reasoningContent, Dictionary<string, JsonElement>? extra)
    {
        if (!string.IsNullOrEmpty(reasoningContent)) return ("reasoning_content", reasoningContent);
        if (extra?.TryGetValue("reasoning", out var alias) == true && alias.ValueKind == JsonValueKind.String
            && alias.GetString() is { Length: > 0 } text)
            return ("reasoning", text);
        return null;
    }

    private static bool IsReasoningAlias(string key, JsonElement value) =>
        key == "reasoning" && value.ValueKind is JsonValueKind.String or JsonValueKind.Null;

    private static StopReason MapFinishReason(string? finish) => finish switch
    {
        "tool_calls" or "function_call" => StopReason.ToolUse,
        "length" => StopReason.MaxOutputTokens,
        "content_filter" => StopReason.ContentFilter,
        "stop" or null => StopReason.EndTurn,
        _ => throw new ModelProviderException("ProviderError", "Unsupported provider finish_reason."),
    };

    private static string Role(MessageRole role) => role switch
    {
        MessageRole.System => "system",
        MessageRole.Assistant => "assistant",
        MessageRole.Tool => "tool",
        _ => "user",
    };

    private static JsonElement ParseJsonElementOrEmpty(string json)
    {
        if (string.IsNullOrWhiteSpace(json)) return JsonDocument.Parse("{}").RootElement.Clone();
        try { return JsonDocument.Parse(json).RootElement.Clone(); }
        catch (JsonException) { return JsonDocument.Parse("{}").RootElement.Clone(); }
    }

    private static bool IsRetryableStatus(int status) => status is 408 or 429 || status >= 500;

    internal static ModelProviderException ErrorFromBody(int status, string body) =>
        ProviderResilience.ErrorFromBody(status, body);

    private sealed class ToolAccumulator(int index)
    {
        public int Index { get; } = index;
        public string? Id { get; set; }
        public StringBuilder Name { get; } = new();
        public StringBuilder Arguments { get; } = new();
    }
}

/// <summary>Error tipado del provider.</summary>
public sealed class ModelProviderException : InvalidOperationException
{
    private readonly string _detail;
    public string Kind { get; }
    public int? StatusCode { get; }
    /// <summary>Allowlisted response metadata, never credentials or arbitrary headers.</summary>
    public ProviderFailureDetails? ResponseDetails { get; internal set; }

    public ModelProviderException(string kind, string message, int? statusCode = null, Exception? innerException = null)
        : base("provider " + kind + ": " + message, innerException)
    {
        Kind = kind;
        StatusCode = statusCode;
        _detail = message;
    }

    public override string Message => "provider " + Kind + ": " + _detail;
}

public sealed record ProviderFailureDetails(string Kind, int StatusCode, string? ErrorType,
    string? RequestId, DateTimeOffset? RetryAfterUtc);

[JsonSourceGenerationOptions(PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase, DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull)]
[JsonSerializable(typeof(ChatRequestDto))]
[JsonSerializable(typeof(ChatCompletionResponse))]
[JsonSerializable(typeof(ChatChunk))]
[JsonSerializable(typeof(TokenizeRequestDto))]
[JsonSerializable(typeof(TokenizeResponseDto))]
[JsonSerializable(typeof(ChatToolChoice))]
[JsonSerializable(typeof(Dictionary<string, JsonElement>))]
[JsonSerializable(typeof(string))]
internal partial class OpenAiJsonContext : JsonSerializerContext;

internal sealed class ChatRequestDto
{
    [JsonPropertyName("reasoning_effort")]
    public string? ReasoningEffort { get; set; }

    [JsonPropertyName("chat_template_kwargs")]
    public Dictionary<string, bool>? ChatTemplateKwargs { get; set; }
    public string Model { get; set; } = "";
    public List<ChatRequestMessage> Messages { get; set; } = [];
    public List<ChatRequestTool>? Tools { get; set; }
    [JsonPropertyName("tool_choice")] public JsonElement? ToolChoice { get; set; }
    public bool Stream { get; set; }
    [JsonPropertyName("stream_options")]
    public ChatStreamOptions? StreamOptions { get; set; }
    [JsonPropertyName("max_tokens")]
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
    public long? MaxTokens { get; set; }
}
internal sealed record ChatStreamOptions([property: JsonPropertyName("include_usage")] bool IncludeUsage);
internal sealed class ChatRequestMessage
{
    public string Role { get; set; } = "";
    public JsonElement? Content { get; set; }
    [JsonPropertyName("tool_calls")] public List<ChatRequestToolCall>? ToolCalls { get; set; }
    [JsonPropertyName("tool_call_id")] public string? ToolCallId { get; set; }
    [JsonExtensionData] public Dictionary<string, JsonElement> Extra { get; } = new(StringComparer.Ordinal);
}
internal sealed class ChatRequestTool { public string Type { get; set; } = "function"; public ChatRequestFunction Function { get; set; } = new(); }
internal sealed class ChatRequestFunction { public string Name { get; set; } = ""; public string Description { get; set; } = ""; public JsonElement Parameters { get; set; } }
internal sealed class ChatRequestToolCall { public string Id { get; set; } = ""; public string Type { get; set; } = "function"; public ChatRequestFunctionCall Function { get; set; } = new(); }
internal sealed class ChatRequestFunctionCall { public string Name { get; set; } = ""; public string Arguments { get; set; } = "{}"; }
internal sealed class ChatToolChoice { public string Type { get; set; } = "function"; public ChatToolChoiceFunction Function { get; set; } = new(); }
internal sealed class ChatToolChoiceFunction { public string Name { get; set; } = ""; }
internal sealed class ChatCompletionResponse
{
    public string? Model { get; set; }
    public List<ChatChoice>? Choices { get; set; }
    public ChatUsage? Usage { get; set; }
}
internal sealed class ChatChoice { public ChatMessageDto? Message { get; set; } [JsonPropertyName("finish_reason")] public string? FinishReason { get; set; } }
internal sealed class ChatMessageDto
{
    public string? Content { get; set; }
    [JsonPropertyName("reasoning_content")] public string? ReasoningContent { get; set; }
    [JsonPropertyName("tool_calls")] public List<ChatToolCallDto>? ToolCalls { get; set; }
    [JsonExtensionData] public Dictionary<string, JsonElement>? Extra { get; set; }
}
internal sealed class ChatToolCallDto { public string? Id { get; set; } public ChatFunctionCallDto? Function { get; set; } }
internal sealed class ChatFunctionCallDto { public string? Name { get; set; } public string? Arguments { get; set; } }
internal sealed class ChatUsage
{
    [JsonPropertyName("prompt_tokens")] public long? PromptTokens { get; set; }
    [JsonPropertyName("completion_tokens")] public long? CompletionTokens { get; set; }

    [JsonIgnore]
    public TokenUsageFields Fields =>
        (PromptTokens.HasValue ? TokenUsageFields.Input : TokenUsageFields.None)
        | (CompletionTokens.HasValue ? TokenUsageFields.Output : TokenUsageFields.None);
}
internal sealed class ChatChunk
{
    public List<ChatChunkChoice>? Choices { get; set; }
    public ChatUsage? Usage { get; set; }
}
internal sealed class ChatChunkChoice { public int Index { get; set; } public ChatDelta? Delta { get; set; } [JsonPropertyName("finish_reason")] public string? FinishReason { get; set; } }
internal sealed class ChatDelta
{
    public string? Content { get; set; }
    [JsonPropertyName("reasoning_content")] public string? ReasoningContent { get; set; }
    [JsonPropertyName("tool_calls")] public List<ChatToolDelta>? ToolCalls { get; set; }
    [JsonExtensionData] public Dictionary<string, JsonElement>? Extra { get; set; }
}
internal sealed class ChatToolDelta { public int Index { get; set; } public string? Id { get; set; } public ChatFunctionDelta? Function { get; set; } }
internal sealed class ChatFunctionDelta { public string? Name { get; set; } public string? Arguments { get; set; } }
