namespace OmniCore.Tests;

using System.Text.Json;
using OmniCore.Domain;
using OmniCore.Host;
using OmniCore.Models;

public sealed class ChatGptVisionCatalogTests : IDisposable
{
    private readonly string _root = Path.Combine(Path.GetTempPath(), "omni-chatgpt-vision-" + Guid.NewGuid().ToString("N"));
    private string Config => Path.Combine(_root, "config");
    private const string Providers = "providers:\n  chatgpt:\n    family: OpenAIResponses\n    profile: codex\n    baseUrl: https://chatgpt.com/backend-api\n";
    private const string Models = "models:\n  luna: {provider: chatgpt, context: 32768, aliases: [fast]}\n  explicit-text: {provider: chatgpt, inputModalities: [text]}\n  explicit-image: {provider: chatgpt, inputModalities: [text, image]}\n  unknown-frontier: {provider: chatgpt}\n";

    public ChatGptVisionCatalogTests()
    {
        Directory.CreateDirectory(Config);
        File.WriteAllText(Path.Combine(Config, "providers.yaml"), Providers);
        File.WriteAllText(Path.Combine(Config, "models.yaml"), Models);
    }

    [Fact]
    public void Account_catalog_vision_survives_registration_and_reload_without_rewriting_user_modalities()
    {
        using var json = JsonDocument.Parse("""
            {"models":[
              {"slug":"luna","visibility":"list","input_modalities":["text","image"]},
              {"slug":"explicit-text","visibility":"list","input_modalities":["text","image"]},
              {"slug":"explicit-image","visibility":"list","input_modalities":["text"]},
              {"slug":"new-model","visibility":"list","input_modalities":["text","image"]}]}
            """);
        var catalog = ChatGptModelCatalog.Parse(json.RootElement);
        ModelCatalogRegistration.RegisterChatGpt(Config, catalog);
        var loaded = OmniHost.LoadUserConfiguration(Config);
        Assert.Equal(new[] { "text", "image" }, loaded.Registry.Model("luna")!.InputModalities);
        Assert.Equal(new[] { "text", "image" }, loaded.Registry.Model("new-model")!.InputModalities);
        Assert.Equal(new[] { "fast" }, loaded.Registry.Model("luna")!.Aliases);
        Assert.Equal(new[] { "text" }, loaded.Registry.Model("explicit-text")!.InputModalities);
        Assert.Equal(new[] { "text", "image" }, loaded.Registry.Model("explicit-image")!.InputModalities);
        Assert.Equal(new[] { "text" }, loaded.Registry.Model("unknown-frontier")!.InputModalities);
        var yaml = File.ReadAllText(Path.Combine(Config, "models.yaml"));
        Assert.Equal(2, yaml.Split("inputModalities:").Length - 1); // Only the user's two explicit declarations.
        var provider = loaded.Registry.Provider("chatgpt")!;
        var profile = new ModelProfileResolver().Resolve(loaded.Registry.Model("luna")!, provider);
        Assert.True(MediaReadAvailability.CanExpose(provider, profile, new HarnessPolicyResolver().Resolve(profile)));
        Assert.Equal(new[] { "text" }, profile.OutputModalities); // Seeing images does not authorize image generation.
    }

    [Fact]
    public void Metadata_only_refresh_updates_existing_models_and_removes_stale_vision_without_touching_yaml()
    {
        AvailableChatGptModel[] catalog = [new("luna", "Luna", InputModalities: ["text", "image"])];
        ModelCatalogRegistration.RegisterChatGpt(Config, catalog);
        Assert.Equal(Models, File.ReadAllText(Path.Combine(Config, "models.yaml")));
        Assert.Contains("image", OmniHost.LoadModelRegistry(Config).Model("luna")!.InputModalities);
        ModelCatalogRegistration.RegisterChatGpt(Config, [catalog[0] with { InputModalities = ["text"] }]);
        Assert.Equal(new[] { "text" }, OmniHost.LoadModelRegistry(Config).Model("luna")!.InputModalities);
        ModelCatalogRegistration.RegisterChatGpt(Config, [catalog[0] with { InputModalities = null }]);
        Assert.Equal(new[] { "text" }, OmniHost.LoadModelRegistry(Config).Model("luna")!.InputModalities);
        Assert.Equal(Models, File.ReadAllText(Path.Combine(Config, "models.yaml")));
        Assert.Equal(Providers, File.ReadAllText(Path.Combine(Config, "providers.yaml")));
    }

    [Fact]
    public void Catalog_modalities_are_bound_to_the_original_provider_and_endpoint()
    {
        var metadata = new ChatGptCatalogReasoning("chatgpt", [], new() { ["luna"] = ["text", "image"] });
        var loader = new ConfigLoader();
        foreach (var providers in new[] { Providers.Replace("profile: codex", "profile: api"),
            Providers.Replace("https://chatgpt.com/backend-api", "https://fixture.invalid"),
            Providers.Replace("OpenAIResponses", "OpenAiChatCompatible") })
        {
            var loaded = loader.Load(providers, Models, null, metadata, null);
            Assert.DoesNotContain("image", loaded.Registry.Model("luna")!.InputModalities);
        }
    }

    [Fact]
    public void Existing_reasoning_cache_remains_compatible_and_corrupt_metadata_does_not_enable_vision()
    {
        var path = Path.Combine(Config, ChatGptCatalogReasoning.FileName);
        File.WriteAllText(path, """{"providerId":"chatgpt","levels":{"luna":["medium"]}}""");
        var loaded = OmniHost.LoadUserConfiguration(Config);
        Assert.Equal(new[] { "medium" }, loaded.Registry.Model("luna")!.ReasoningCapability.EffortLevels);
        Assert.DoesNotContain("image", loaded.Registry.Model("luna")!.InputModalities);
        File.WriteAllText(path, "{invalid");
        Assert.DoesNotContain("image", OmniHost.LoadModelRegistry(Config).Model("luna")!.InputModalities);
    }

    public void Dispose() => Directory.Delete(_root, recursive: true);
}
