namespace OmniCore.Client;

public static class ClaudeAccountSetupResources
{
    private static readonly Dictionary<string, string[]> Rows = new(StringComparer.Ordinal)
    {
        ["configure"] = ["Configurar cuenta…", "Configure account…", "Configurer le compte…", "Configura account…"],
        ["configure_login"] = ["Configurar e iniciar sesión…", "Configure and sign in…", "Configurer et se connecter…", "Configura e accedi…"],
        ["empty"] = ["Aún no hay una cuenta Claude configurada. Elige Iniciar sesión para revisar y guardar su conexión OAuth; después se abrirá el navegador.", "No Claude account is configured yet. Choose Sign in to review and save the OAuth connection; the browser will then open.", "Aucun compte Claude n’est configuré. Choisissez Se connecter pour vérifier et enregistrer la connexion OAuth ; le navigateur s’ouvrira ensuite.", "Nessun account Claude è configurato. Scegli Accedi per verificare e salvare la connessione OAuth; poi si aprirà il browser."],
        ["intro"] = ["Edita la identidad y las instrucciones propias del agente. Las opciones técnicas de OAuth están al final.", "Edit your agent identity and instructions. Technical OAuth options are below.", "Modifiez l’identité et les instructions de votre agent. Les options techniques OAuth sont en dessous.", "Modifica l’identità e le istruzioni del tuo agente. Le opzioni tecniche OAuth sono in fondo."],
        ["provider"] = ["Identificador de la conexión", "Connection identifier", "Identifiant de connexion", "Identificatore connessione"],
        ["base"] = ["URL de inferencia", "Inference URL", "URL d’inférence", "URL inferenza"],
        ["client"] = ["ID público del cliente OAuth", "Public OAuth client ID", "Identifiant public du client OAuth", "ID pubblico client OAuth"],
        ["agent"] = ["User-Agent (debe incluir {version})", "User-Agent (must include {version})", "User-Agent (doit inclure {version})", "User-Agent (deve includere {version})"],
        ["system"] = ["Mensaje de sistema del agente", "Agent system message", "Message système de l’agent", "Messaggio di sistema dell’agente"],
        ["system_help"] = ["Complementa las instrucciones de OmniCore. Vacío = predeterminado. Máx. 8192 caracteres. Shift+Enter: nueva línea.", "Supplements OmniCore’s instructions. Blank = default. Max. 8192 characters. Shift+Enter: new line.", "Complète les instructions d’OmniCore. Vide = défaut. Max. 8192 caractères. Maj+Entrée : nouvelle ligne.", "Integra le istruzioni di OmniCore. Vuoto = predefinito. Max. 8192 caratteri. Maiusc+Invio: nuova riga."],
        ["system_invalid"] = ["El mensaje de sistema admite hasta 8192 caracteres de texto; conserva sólo tabulaciones y saltos de línea como controles.", "The system message accepts up to 8192 text characters; only tabs and line breaks are allowed as controls.", "Le message système accepte jusqu’à 8192 caractères de texte ; seuls les tabulations et retours à la ligne sont admis comme contrôles.", "Il messaggio di sistema accetta fino a 8192 caratteri di testo; solo tabulazioni e ritorni a capo sono ammessi come controlli."],
        ["scopes"] = ["Scopes (separados por espacios)", "Scopes (space separated)", "Scopes (séparés par des espaces)", "Scope (separati da spazi)"],
        ["authorize"] = ["URL de autorización OAuth", "OAuth authorization URL", "URL d’autorisation OAuth", "URL autorizzazione OAuth"],
        ["token"] = ["URL de intercambio y renovación", "Token exchange and refresh URL", "URL d’échange et de renouvellement", "URL scambio e rinnovo token"],
        ["profile"] = ["URL de perfil (opcional)", "Profile URL (optional)", "URL du profil (facultative)", "URL profilo (opzionale)"],
        ["roles"] = ["URL de roles (opcional)", "Roles URL (optional)", "URL des rôles (facultative)", "URL ruoli (opzionale)"],
        ["advanced"] = ["Mostrar opciones de conexión", "Show connection options", "Afficher les options de connexion", "Mostra opzioni connessione"],
        ["less"] = ["Ocultar opciones de conexión", "Hide connection options", "Masquer les options de connexion", "Nascondi opzioni connessione"],
        ["save_login"] = ["Guardar e iniciar sesión", "Save and sign in", "Enregistrer et se connecter", "Salva e accedi"],
        ["save"] = ["Guardar configuración", "Save configuration", "Enregistrer la configuration", "Salva configurazione"],
        ["saved"] = ["Conexión guardada. Ya puedes iniciar sesión con esta cuenta.", "Connection saved. You can now sign in with this account.", "Connexion enregistrée. Vous pouvez maintenant vous connecter avec ce compte.", "Connessione salvata. Ora puoi accedere con questo account."],
        ["navigation"] = ["Enter: siguiente campo o activar botón · Tab / Shift+Tab: recorrer · Esc: cancelar sin guardar.", "Enter: next field or activate button · Tab / Shift+Tab: navigate · Esc: cancel without saving.", "Entrée : champ suivant ou activer · Tab / Maj+Tab : naviguer · Échap : annuler sans enregistrer.", "Invio: campo seguente o attiva pulsante · Tab / Maiusc+Tab: naviga · Esc: annulla senza salvare."],
        ["changed"] = ["La configuración cambió en otra ventana. Vuelve a abrir el formulario; no se sobrescribió nada.", "Configuration changed in another window. Reopen the form; nothing was overwritten.", "La configuration a changé ailleurs. Rouvrez le formulaire ; rien n’a été écrasé.", "La configurazione è cambiata altrove. Riapri il modulo; nulla è stato sovrascritto."],
        ["duplicate"] = ["Ese identificador ya existe. Elige otro para conservar la conexión actual.", "That identifier already exists. Choose another to preserve the current connection.", "Cet identifiant existe déjà. Choisissez-en un autre pour conserver la connexion actuelle.", "L’identificatore esiste già. Scegline un altro per conservare la connessione attuale."],
        ["invalid"] = ["Revisa los campos de conexión: URLs HTTPS, cliente y scopes no vacíos, y User-Agent con {version}.", "Check connection fields: HTTPS URLs, nonempty client ID and scopes, and User-Agent with {version}.", "Vérifiez les champs : URL HTTPS, client et scopes non vides, User-Agent avec {version}.", "Verifica i campi: URL HTTPS, client e scope non vuoti, User-Agent con {version}."],
        ["unavailable"] = ["No se pudo leer o guardar la conexión. Revisa la configuración de usuario y sus permisos de archivo.", "Could not read or save the connection. Check user configuration and file permissions.", "Impossible de lire ou d’enregistrer la connexion. Vérifiez la configuration utilisateur et les droits des fichiers.", "Impossibile leggere o salvare la connessione. Verifica la configurazione utente e i permessi dei file."],
    };
    public static string Get(string locale, string key) => Rows.TryGetValue(key, out var values)
        ? values[locale switch { "en" => 1, "fr" => 2, "it" => 3, _ => 0 }] : key;
}
