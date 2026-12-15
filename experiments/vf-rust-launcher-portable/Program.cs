using System.Diagnostics;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

namespace VoiceFollowing.Experimental;

internal static class Program
{
    private const string Marker = "voicefollowing-portable-prototype-v1\n";
    private static readonly string Root = Path.GetFullPath(AppContext.BaseDirectory);
    private static string Server(string root) => Path.Combine(root, "vf-server-rs.exe");
    private static string AudioDecoder(string root)
    {
        var toolsDecoder = Path.Combine(root, "StemBatch", ".tools", "ffmpeg.exe");
        return SafeItem(toolsDecoder, false) ? toolsDecoder : Path.Combine(root, "ffmpeg.exe");
    }
    private static string Browser(string root) => Path.Combine(root, "WebView2Runtime");
    private static string? BrowserFolder(string root)
    {
        var fixedRuntime = Browser(root);
        if (SafeItem(fixedRuntime, true) && SafeItem(Path.Combine(fixedRuntime, "msedgewebview2.exe"), false))
            return fixedRuntime;
        try { _ = CoreWebView2Environment.GetAvailableBrowserVersionString(null); return null; }
        catch (WebView2RuntimeNotFoundException ex) {
            throw new InvalidOperationException("Installa Microsoft Edge WebView2 Runtime per usare VoiceFollowing.", ex);
        }
    }

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern bool SetForegroundWindow(IntPtr window);
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern bool IsIconic(IntPtr window);
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern bool ShowWindowAsync(IntPtr window, int command);

    private static bool ActivateExisting()
    {
        using var current = Process.GetCurrentProcess();
        foreach (var other in Process.GetProcessesByName(current.ProcessName))
        {
            using (other)
            {
                try
                {
                    if (other.Id == current.Id || other.SessionId != current.SessionId) continue;
                    var handle = other.MainWindowHandle;
                    if (handle == IntPtr.Zero || !other.MainWindowTitle.StartsWith("VoiceFollowing", StringComparison.Ordinal)) continue;
                    if (IsIconic(handle)) ShowWindowAsync(handle, 9);
                    SetForegroundWindow(handle);
                    return true;
                }
                catch (Exception ex) when (ex is InvalidOperationException or System.ComponentModel.Win32Exception) { }
            }
        }
        return false;
    }

    [STAThread]
    private static void Main(string[] args)
    {
        // The root override is valid only for a filesystem-only self-check.
        if (args.Contains("--self-check") || args.Contains("--self-check-root"))
        {
            var index = Array.IndexOf(args, "--self-check-root");
            if (index >= 0 && index + 1 >= args.Length) { Environment.ExitCode = 2; return; }
            string root = index >= 0 ? Path.GetFullPath(args[index + 1]) : Root;
            if (!Ready(root)) Environment.ExitCode = 1;
            return;
        }
        // A named handle lives until the UI and its backend have both shut down.
        using var instance = new Mutex(false, @"Local\VoiceFollowing.Portable.SingleInstance", out var first);
        if (!first || ActivateExisting())
        {
            if (!first) ActivateExisting();
            return;
        }
        if (!Ready(Root)) { MessageBox.Show("Componenti della prova portabile mancanti o non validi.", "VoiceFollowing T8"); return; }
        ApplicationConfiguration.Initialize();
        Application.Run(new PreviewWindow());
    }

    private static bool SafeItem(string path, bool directory)
    {
        try
        {
            if (directory ? !Directory.Exists(path) : !File.Exists(path)) return false;
            return (File.GetAttributes(path) & FileAttributes.ReparsePoint) == 0;
        }
        catch (IOException) { return false; }
        catch (UnauthorizedAccessException) { return false; }
    }

    private static bool Ready(string root)
    {
        try
        {
            var marker = Path.Combine(root, "VF-PORTABLE-EXPERIMENTAL");
            return SafeItem(root, true) && SafeItem(marker, false) && File.ReadAllText(marker) == Marker &&
                SafeItem(Server(root), false) && SafeItem(AudioDecoder(root), false) && BrowserReady(root) &&
                SafeItem(Path.Combine(root, "ui"), true) && SafeItem(Path.Combine(root, "ui", "index.html"), false) &&
                SafeItem(Path.Combine(root, "data"), true) && SafeItem(Path.Combine(root, "StemBatch"), true) &&
                SafeItem(Path.Combine(root, ".runtime"), true) &&
                SafeOptionalDirectory(Path.Combine(root, ".runtime", "launcher")) &&
                SafeOptionalDirectory(Path.Combine(root, ".runtime", "launcher", "tmp")) &&
                SafeOptionalDirectory(Path.Combine(root, ".runtime", "launcher", "cache")) &&
                SafeOptionalDirectory(Path.Combine(root, ".runtime", "launcher", "webview"));
        }
        catch (IOException) { return false; }
        catch (UnauthorizedAccessException) { return false; }
    }

    private static bool SafeOptionalDirectory(string path) =>
        !File.Exists(path) && (!Directory.Exists(path) || SafeItem(path, true));

    private static bool BrowserReady(string root)
    {
        try { BrowserFolder(root); return true; }
        catch (InvalidOperationException) { return false; }
    }

    private sealed class PreviewWindow : Form
    {
        private readonly WebView2 view = new() { Dock = DockStyle.Fill };
        private Process? server;
        private CancellationTokenSource? startup;
        private readonly string runtime = Path.Combine(Root, ".runtime", "launcher");

        internal PreviewWindow()
        {
            Text = "VoiceFollowing · 1.1.0 RC3";
            Width = 1200; Height = 800; MinimumSize = new Size(640, 480);
            Controls.Add(view);
            Shown += async (_, _) => await StartAsync();
            FormClosed += (_, _) =>
            {
                startup?.Cancel();
                Stop();
            };
        }

        private async Task StartAsync()
        {
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(25));
            startup = timeout;
            try
            {
                Directory.CreateDirectory(runtime);
                var tmp = Path.Combine(runtime, "tmp");
                Directory.CreateDirectory(tmp);
                var serverReady = StartServerAsync(tmp, timeout.Token);
                var browserReady = InitializeBrowserAsync(timeout.Token);
                // Both awaits resume on the window thread. WebView2 needs its message pump.
                await Task.WhenAll(serverReady, browserReady);
                timeout.Token.ThrowIfCancellationRequested();
                var port = await serverReady;
                var browser = view.CoreWebView2;
                browser.AddWebResourceRequestedFilter("https://www.youtube-nocookie.com/embed/*",
                    CoreWebView2WebResourceContext.Document, CoreWebView2WebResourceRequestSourceKinds.Document);
                browser.WebResourceRequested += (_, eventArgs) =>
                {
                    if (Uri.TryCreate(eventArgs.Request.Uri, UriKind.Absolute, out var uri) &&
                        uri.Scheme == Uri.UriSchemeHttps && uri.IsDefaultPort && uri.Host == "www.youtube-nocookie.com" &&
                        uri.AbsolutePath.StartsWith("/embed/", StringComparison.Ordinal))
                        eventArgs.Request.Headers.SetHeader("Referer", "https://voicefollowing.desktop/");
                };
                var origin = $"http://127.0.0.1:{port}/";
                appOrigin = origin;
                browser.WebMessageReceived += (_, args) =>
                {
                    if (args.Source != origin || args.WebMessageAsJson != "\"vf-finish-close\"" || IsDisposed || Disposing) return;
                    closingApproved = true;
                    BeginInvoke(new Action(Close));
                };
                browser.WebMessageReceived += (_, args) =>
                {
                    if (args.Source != origin || args.WebMessageAsJson != "\"vf-open-mic-settings\"") return;
                    try
                    {
                        Process.Start(new ProcessStartInfo("ms-settings:privacy-microphone") { UseShellExecute = true });
                    }
                    catch (System.ComponentModel.Win32Exception) { /* The in-app hint remains visible. */ }
                };
                // Each launch has its own loopback port. Carry only the explicit setup choices.
                var prefs = Path.Combine(runtime, "setup-preferences.json");
                var names = new[] { "vf-demand-v1", "vf-first-setup-v3", "vf-video-action-v2" };
                var saved = new Dictionary<string, string?>();
                try
                {
                    if (SafeItem(prefs, false) && new FileInfo(prefs).Length <= 65536)
                        saved = System.Text.Json.JsonSerializer.Deserialize<Dictionary<string, string?>>(File.ReadAllText(prefs)) ?? new();
                }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Text.Json.JsonException) { }
                var seed = System.Text.Json.JsonSerializer.Serialize(names.Select(k => saved.GetValueOrDefault(k)));
                browser.WebMessageReceived += (_, args) =>
                {
                    if (args.Source != origin || args.WebMessageAsJson.Length > 65536 || !args.WebMessageAsJson.StartsWith("[")) return;
                    try
                    {
                        var values = System.Text.Json.JsonSerializer.Deserialize<string?[]>(args.WebMessageAsJson);
                        if (values == null || values.Length != names.Length) return;
                        var tmpFile = prefs + "." + Guid.NewGuid().ToString("N");
                        File.WriteAllText(tmpFile, System.Text.Json.JsonSerializer.Serialize(names.Zip(values).ToDictionary(x => x.First, x => x.Second)));
                        File.Move(tmpFile, prefs, true);
                    }
                    catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Text.Json.JsonException)
                    {
                        browser.PostWebMessageAsString("vf-setup-save-failed");
                    }
                };
                await browser.AddScriptToExecuteOnDocumentCreatedAsync($$"""
                    (() => {
                      if (window !== top || location.href !== '{{origin}}') return;
                      const keys = {{System.Text.Json.JsonSerializer.Serialize(names)}};
                      const values = {{seed}};
                      keys.forEach((k,i) => values[i] == null ? localStorage.removeItem(k) : localStorage.setItem(k,values[i]));
                      const save = () => chrome.webview.postMessage(keys.map(k => localStorage.getItem(k)));
                      window.addEventListener('change', e => {
                        if (['vf-demand','vf-video-choice'].includes(e.target.id)) save();
                      });
                      window.addEventListener('click', e => { if (e.target.closest('#first-skip')) save(); });
                      chrome.webview.addEventListener('message', e => {
                        if (e.data === 'vf-setup-save-failed') document.title = 'VoiceFollowing · Preferenze non salvate';
                      });
                    })();
                    """);
                browser.Settings.AreBrowserAcceleratorKeysEnabled = false;
                browser.Navigate(origin);
            }
            catch (Exception ex)
            {
                Stop();
                if (!IsDisposed && !Disposing)
                {
                    var message = ex is OperationCanceledException
                        ? "VoiceFollowing non è riuscito ad avviarsi entro il tempo previsto."
                        : ex.Message;
                    MessageBox.Show(message, "VoiceFollowing T8");
                    Close();
                }
            }
            finally { startup = null; }
        }

        private async Task<ushort> StartServerAsync(string tmp, CancellationToken cancellation)
        {
            var start = new ProcessStartInfo(Server(Root))
            {
                WorkingDirectory = Root, UseShellExecute = false, CreateNoWindow = true,
                RedirectStandardOutput = true, RedirectStandardError = true
            };
            foreach (var arg in new[] { "--portable", "--port", "0", "--enable-original-import", "--ffmpeg", AudioDecoder(Root) })
                start.ArgumentList.Add(arg);
            var archiveImport = Path.Combine(Root, "VF-ARCHIVE-IMPORT");
            if (SafeItem(archiveImport, false) && File.ReadAllText(archiveImport) == "voicefollowing-archive-import-v1\n")
                start.ArgumentList.Add("--enable-archive-import");
            foreach (var key in new[] { "TEMP", "TMP", "TMPDIR" }) start.Environment[key] = tmp;
            start.Environment["XDG_CACHE_HOME"] = Path.Combine(runtime, "cache");
            server = Process.Start(start) ?? throw new InvalidOperationException("Server non avviato.");
            server.ErrorDataReceived += (_, e) => { if (e.Data is not null) Debug.WriteLine(e.Data); };
            server.BeginErrorReadLine();
            using var readyTimeout = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
            readyTimeout.CancelAfter(TimeSpan.FromSeconds(15));
            string? line = await server.StandardOutput.ReadLineAsync(readyTimeout.Token);
            const string prefix = "Experimental Rust server: http://127.0.0.1:";
            if (line is null || !line.StartsWith(prefix, StringComparison.Ordinal))
                throw new InvalidOperationException("Risposta di avvio del server non riconosciuta.");
            var portText = line[prefix.Length..].TrimEnd('/');
            if (!ushort.TryParse(portText, out var port) || port == 0)
                throw new InvalidOperationException("Porta locale non valida.");
            return port;
        }

        private async Task InitializeBrowserAsync(CancellationToken cancellation)
        {
            var environment = await CoreWebView2Environment.CreateAsync(BrowserFolder(Root),
                Path.Combine(runtime, "webview")).WaitAsync(cancellation);
            cancellation.ThrowIfCancellationRequested();
            await view.EnsureCoreWebView2Async(environment).WaitAsync(cancellation);
        }

        private bool closingApproved;
        private bool checkingClose;
        private string? appOrigin;

        protected override async void OnFormClosing(FormClosingEventArgs e)
        {
            base.OnFormClosing(e);
            if (e.Cancel || closingApproved || e.CloseReason != CloseReason.UserClosing ||
                appOrigin == null || view.CoreWebView2 is not { } browser || browser.Source != appOrigin) return;
            e.Cancel = true;
            if (checkingClose) return;
            checkingClose = true;
            bool defer = false;
            try
            {
                var response = await browser.ExecuteScriptAsync("window.vfRequestClose?.() !== false")
                    .WaitAsync(TimeSpan.FromMilliseconds(900));
                defer = response == "false";
            }
            catch (Exception ex) when (ex is InvalidOperationException or TimeoutException or System.Runtime.InteropServices.COMException)
            {
                // A missing or unresponsive page must not prevent exit.
            }
            finally { checkingClose = false; }
            if (!defer && !IsDisposed && !Disposing)
            {
                closingApproved = true;
                BeginInvoke(new Action(Close));
            }
        }

        private void Stop()
        {
            try { if (server is { HasExited: false }) server.Kill(entireProcessTree: true); }
            catch (InvalidOperationException) { }
            server?.Dispose(); server = null;
        }
    }
}
