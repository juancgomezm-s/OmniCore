using OmniCore.Client;
using OmniCore.Domain;
using OmniCore.Host;
using OmniCore.Models;

namespace OmniCore.Tests;

public sealed class ProviderFailureDiagnosticTests
{
    [Theory]
    [InlineData("es")]
    [InlineData("en")]
    [InlineData("fr")]
    [InlineData("it")]
    public void A_429_reports_only_known_metadata_and_never_assumes_exhausted_quota(string locale)
    {
        var root = Path.Combine(Path.GetTempPath(), "omni-provider-diagnostic-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        using var runtime = OmniCliRuntime.Create(root);
        var localization = new Localization(locale);
        runtime.Localize = (key, args) => localization.Resolve(key, args);
        var result = new ExplorerTurn.TurnResult(null, StopReason.Error, 1, new(0, 0, 0, 0, 0), [], null)
        {
            FailureDiagnostic = "ModelProviderException: provider RateLimited: #429: Error",
            ProviderFailure = new("RateLimited", 429, "rate_limit_error", "req_fixture", null),
        };
        var messages = new List<string>();
        runtime.ReportTurnFailureDiagnostic(result, messages.Add);
        Assert.Contains(messages, line => line.Contains("HTTP 429"));
        Assert.Contains(messages, line => line.Contains("req_fixture"));
        Assert.Contains(messages, line => line.Contains("rate_limit_error"));
        Assert.Contains(localization.Resolve("cli.runtime.provider.retry_unknown"), messages);
        Assert.DoesNotContain(messages, line => line.Contains("cli.runtime.provider.", StringComparison.Ordinal));
        messages.Clear();
        var retry = new ExplorerTurn.TurnResult(null, StopReason.Error, 1, new(0, 0, 0, 0, 0), [], null)
        { ProviderFailure = result.ProviderFailure with { RetryAfterUtc = DateTimeOffset.Parse("2026-11-26T19:00:00Z") } };
        runtime.ReportTurnFailureDiagnostic(retry, messages.Add);
        Assert.Contains(messages, line => line.Contains("2026-11-26 19:00:00Z"));
        Assert.DoesNotContain(localization.Resolve("cli.runtime.provider.retry_unknown"), messages);
    }
}
