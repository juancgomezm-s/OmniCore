#pragma warning disable CS0618 // Exercise the pinned multiline editor through keyboard events.
using OmniCore.Client;
using OmniCore.Host;
using OmniCore.Infrastructure;
using Terminal.Gui.Drivers;
using Terminal.Gui.Input;
using Terminal.Gui.ViewBase;
using Terminal.Gui.Views;

namespace OmniCore.Tests;

public sealed partial class TuiWiringTests
{
    [Theory]
    [InlineData("es", 80, 25)]
    [InlineData("en", 120, 40)]
    [InlineData("fr", 80, 25)]
    [InlineData("it", 120, 40)]
    public void Claude_form_accepts_typed_text_and_focuses_each_invalid_field_without_losing_the_draft(string locale, int columns, int rows) => RunTuiTest(fx =>
    {
        var paths = new DefaultPlatformPaths(Path.Combine(fx.Root, "claude-editing"));
        var store = new TuiClaudeAccountHost(paths, _ => null);
        var setup = store.ReadConfiguration(null, default);
        store.SaveConfiguration(setup.Revision, null, setup.Draft, default);
        var host = new ConfigurableClaudeAccountFixture(store);
        fx.StartTui(claudeAccounts: host, initialColumns: columns, initialRows: rows,
            localeSelection: new(locale, LocaleSelectionSource.CommandLine));
        KeyWithEffect(fx, KeyCode.F4, () => fx.App.Overlay is not null, "preferencias");
        ChoosePreferenceCategory(fx, "accounts_connections"); ClickId(fx, "preferences-claude-open");
        ClickId(fx, "claude-account-configure");
        var agent = (TextField)EnterControl(fx, "claude-setup-agent");
        var editor = (TextView)EnterControl(fx, "claude-setup-system");
        var advanced = EnterControl(fx, "claude-setup-advanced");
        var token = (TextField)EnterControl(fx, "claude-setup-token");
        var panel = EnterControl(fx, "claude-setup-fields");
        Assert.True(agent.HasFocus);
        Assert.False(token.Visible);
        fx.Invoke(() => agent.Text = "");
        foreach (var character in "omnicore") fx.InjectKey(new Key(character));
        fx.Wait(() => agent.Text.ToString() == "omnicore", "las letras llegan al campo de identidad");
        EnterOnce(fx, () => editor.HasFocus, "Enter lleva al mensaje propio");
        foreach (var character in "Teach clearly.") fx.InjectKey(new Key(character));
        fx.Wait(() => editor.Text.ToString() == "Teach clearly.", "las letras llegan al editor multilínea");
        fx.InjectKey(new Key(KeyCode.Enter | KeyCode.ShiftMask));
        fx.Wait(() => editor.Text.ToString().Contains('\n'), "Shift+Enter inserta una línea");
        foreach (var character in "Use Spanish.") fx.InjectKey(new Key(character));
        fx.Wait(() => editor.Text.ToString().Contains("Use Spanish.", StringComparison.Ordinal), "se puede escribir después del salto");
        var draft = editor.Text.ToString().ReplaceLineEndings("\n");
        EnterOnce(fx, () => advanced.HasFocus, "Enter sale del editor");
        fx.InjectKey(new Key(KeyCode.Tab));
        fx.Wait(() => EnterControl(fx, "claude-setup-save").HasFocus, "Tab llega a Guardar");
        EnterOnce(fx, () => agent.HasFocus, "el guardado inválido vuelve al campo de identidad");
        var notice = EnterControl(fx, "claude-setup-status").Text.ToString();
        Assert.Contains("User-Agent", notice);
        Assert.Contains("{version}", notice);
        Assert.Equal(setup.Draft.UserAgent, store.ReadConfiguration("anthropic", default).Draft.UserAgent);
        Assert.Equal(draft, editor.Text.ToString().ReplaceLineEndings("\n"));
        fx.Invoke(() => { agent.Text = "omnicore/{version}"; token.Text = "http://fixture.invalid/token"; });
        ClickId(fx, "claude-setup-save");
        fx.Wait(() => token.Visible && token.HasFocus, "el campo técnico inválido se revela y recibe foco");
        Assert.Contains(ClaudeAccountSetupResources.Get(locale, "token"), EnterControl(fx, "claude-setup-status").Text.ToString());
        Assert.True(fx.Read(() => token.Frame.Top >= panel.Viewport.Top && token.Frame.Bottom <= panel.Viewport.Bottom));
        Assert.Equal(setup.Draft.TokenUrl, store.ReadConfiguration("anthropic", default).Draft.TokenUrl);
        fx.Invoke(() => token.Text = setup.Draft.TokenUrl);
        ClickId(fx, "claude-setup-save");
        fx.Wait(() => fx.App.Overlay?.Id == "claude-account-preferences", "el formulario válido se guarda y vuelve a la cuenta");
        var saved = store.ReadConfiguration("anthropic", default).Draft;
        Assert.Equal("omnicore/{version}", saved.UserAgent);
        Assert.Equal(draft, saved.AgentSystemPrompt);
        Assert.Equal(0, host.LoginCalls);
    });
}
