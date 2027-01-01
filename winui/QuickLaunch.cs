using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private FrameworkElement QuickLaunch() => new QuickPanel(this).View;

    private sealed partial class QuickPanel
    {
        private sealed record Bookmark(string Name, string Path);
        private sealed record OlderBookmark(string Name, string Path, JsonElement Stamp);
        private sealed record ListedWindow(int Id, string Title, string App, string Key, uint Pid,
            string Desktop, string Screen, bool Here, bool Minimized);

        private static readonly JsonSerializerOptions Json = new(JsonSerializerDefaults.Web);
        private static T Read<T>(JsonElement data) => data.Deserialize<T>(Json)
            ?? throw new InvalidOperationException("Reload Quick launch and try again.");

        private readonly MainWindow host;
        private readonly TextBox query = SearchBox("Find tools, bookmarks, app groups, windows or workspaces   ·   Ctrl+F");
        private readonly TextBlock status = Body("");
        private readonly StackPanel results = Stack();
        private readonly ScrollViewer details = new() { Visibility = Visibility.Collapsed };
        private readonly ScrollViewer listing;
        private readonly ProgressBar progress = new() { IsIndeterminate = true, Visibility = Visibility.Collapsed };
        private Bookmark[] apps = [];
        private OlderBookmark[] older = [];
        private ListedWindow[] windows = [];
        private ulong generation;
        private bool dirty, busy, appsLoaded;

        public FrameworkElement View { get; }

        public QuickPanel(MainWindow host)
        {
            this.host = host;
            host.toolSearches["orbit"] = query;
            host.unsavedChecks.Add(() => dirty);
            query.TextChanged += (_, _) => Render();
            var handoff = new Expander
            {
                Header = "Review an executable from a file selection",
                IsExpanded = host.toolInputs.ContainsKey("orbit"),
                HorizontalAlignment = HorizontalAlignment.Stretch,
                HorizontalContentAlignment = HorizontalAlignment.Stretch
            };
            handoff.Content = Stack(host.InputPicker("orbit", "One local desktop .exe up to 512 MiB.",
                () => handoff.IsExpanded = host.toolInputs.ContainsKey("orbit")),
                Body("A file selection is never a bookmark or permission to launch. Pick that exact app again to verify it."),
                Command("Verify selection…", () => Edit(expected: host.Selection("orbit").Paths.Single())));
            listing = Scroll(query,
                Body("Nothing is discovered automatically. Windows are listed only on request. Launches never pass arguments or documents."),
                Bar(Command("Load bookmarks", LoadApps), Command("Load workspaces", LoadProjects),
                    Command("List windows…", ListWindows), Command("Clear lists", Clear)),
                Bar(Command("Add .exe…", () => Edit(), true), Command("Capture workspace…", Capture),
                    Command("Older bookmarks", LoadOlder)),
                handoff, status, results);
            View = Below(progress, new Grid { Children = { listing, details } });
            Render();
        }

        private Button Command(string title, Func<Task> action, bool primary = false) =>
            host.ActionButton(title, async () =>
            {
                if (busy || host.hostClosing || host.hostCheckingClose || host.hostDialog || host.choosingInputs) return;
                busy = true;
                progress.Visibility = Visibility.Visible;
                listing.IsEnabled = details.IsEnabled = false;
                try { await host.WhileBusyAsync(action); }
                finally
                {
                    listing.IsEnabled = details.IsEnabled = true;
                    progress.Visibility = Visibility.Collapsed;
                    busy = false;
                }
            }, primary);

        private Task<JsonElement> Call(object request) => host.CallAsync(request);

        private Task<bool> Confirm(string title, string detail, string accept) =>
            host.hostIndex == ToolPage("orbit")
                ? host.ReviewDialogAsync(title, new ScrollViewer
                {
                    MaxHeight = Math.Max(180, host.Root.ActualHeight * .45), Content = Body(detail)
                }, accept)
                : Task.FromResult(false);

        private void Show(FrameworkElement content, bool draft = true)
        {
            dirty = draft;
            listing.Visibility = Visibility.Collapsed;
            details.Content = content;
            details.Visibility = Visibility.Visible;
            details.ChangeView(null, 0, null, true);
        }

        private void Back()
        {
            dirty = false;
            details.Content = null;
            details.Visibility = Visibility.Collapsed;
            listing.Visibility = Visibility.Visible;
            Render();
        }

        private async Task Clear()
        {
            await Call(new { op = "orbit.clear", requested = true });
            apps = [];
            older = [];
            windows = [];
            appsLoaded = false;
            ForgetProjects();
            query.Text = "";
            Render();
        }

        private void Render()
        {
            var terms = query.Text.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
            bool Match(string text) => terms.All(term => text.Contains(term, StringComparison.CurrentCultureIgnoreCase));
            results.Children.Clear();
            string appCount = appsLoaded ? $"{apps.Length}/64 bookmarks" : "Bookmarks not loaded";
            string workspaceCount = loaded ? $"{projects.Length} workspaces · {groups.Count} grouped apps" : "Workspaces not loaded";
            status.Text = $"{appCount}   ·   {workspaceCount}   ·   {windows.Length} listed windows";
            ShowProjects(Match);
            foreach (var app in apps)
            {
                string search = $"{app.Name} {app.Path} {groups.GetValueOrDefault(app.Path)}";
                var open = windows.Where(w => w.Key.Equals(app.Path, StringComparison.OrdinalIgnoreCase))
                    .OrderByDescending(w => w.Here).ToArray();
                var hits = open.Where(w => Match($"{search} {Describe(w)}")).ToArray();
                if (open.Length == 0 ? !Match(search) : hits.Length == 0) continue;
                var actions = Bar();
                if (open.Length == 0) actions.Children.Add(Command("Review launch…", () => Launch(app)));
                actions.Children.Add(Command("Edit…", () => Edit(app)));
                actions.Children.Add(Command("Remove…", () => Remove(app)));
                var card = Stack(Heading(app.Name), Body(app.Path), actions);
                foreach (var w in hits) card.Children.Add(WindowRow(w));
                results.Children.Add(Card(card));
            }
            foreach (var old in older.Where(a => Match($"{a.Name} {a.Path}")))
            {
                results.Children.Add(Card(Stack(Heading($"{old.Name}   ·   Unverified older bookmark"), Body(old.Path),
                    Caption("Not launchable. Verify the exact .exe to make a new bookmark. Forget this older entry separately."),
                    Bar(Command("Verify again…", () => Edit(expected: old.Path, label: old.Name)),
                        Command("Forget older entry…", () => RemoveOlder(old))))));
            }
            foreach (var w in windows.Where(w => !apps.Any(a => a.Path.Equals(w.Key, StringComparison.OrdinalIgnoreCase))
                && Match($"{Describe(w)} {w.Key} {groups.GetValueOrDefault(w.Key)}")))
                results.Children.Add(Card(WindowRow(w)));
            var tools = Tools.Where(t => t.Key != "orbit" && Match($"{t.Name} {t.Group} {t.Summary} {t.Keywords}")).ToArray();
            if (tools.Length > 0) results.Children.Add(RustyUi.Tiles(tools.Select(host.ToolLink), 270, 3));
            if (results.Children.Count == 0)
            {
                results.Children.Add(RustyUi.Empty("\uE721", "No matches in the loaded lists", "Try a shorter search, or load bookmarks, workspaces or windows above."));
                results.Children.Add(LocalButton("Clear search", () => { query.Text = ""; query.Focus(FocusState.Keyboard); }));
            }
        }

        private static string Describe(ListedWindow w) =>
            $"{w.App}   ·   {w.Title}\n{w.Screen}   ·   {w.Desktop}   ·   PID {w.Pid}{(w.Minimized ? "   ·   Minimized" : "")}";

        private FrameworkElement WindowRow(ListedWindow w)
        {
            var actions = Bar(Command("Switch…", async () =>
            {
                if (!await Confirm("Switch to this window?", $"{Describe(w)}\n{w.Key}\n\nRecheck the listed windows once before switching.", "Switch")) return;
                var result = await Call(new { op = "orbit.switch", requested = true, confirmed = true, id = w.Id, generation });
                var hwnd = (nint)result.GetProperty("hwnd").GetInt64();
                if (GetWindowThreadProcessId(hwnd, out uint pid) == 0 || pid != w.Pid || pid != result.GetProperty("pid").GetUInt32())
                    throw new InvalidOperationException("Window replaced. List windows again.");
                if (result.GetProperty("minimized").GetBoolean()) ShowWindowAsync(hwnd, 9);
                if (!SetForegroundWindow(hwnd)) host.Notify("Windows prevented switching. Select the window on the taskbar.");
            }));
            if (w.Key.Length != 0) actions.Children.Add(Command("Group…", () => Group(w.Key)));
            var text = Body(Describe(w));
            ToolTipService.SetToolTip(text, w.Key);
            return Row(new FontIcon { Glyph = "\uE8A9" }, text, actions);
        }

        private async Task ListWindows()
        {
            if (!await Confirm("List open windows once?",
                "Read visible window titles, application paths, process IDs, displays and virtual desktops. Nothing is saved until you explicitly save an app group or workspace.", "List")) return;
            var data = await Call(new { op = "orbit.windows", requested = true, confirmed = true, host = Environment.ProcessId });
            generation = data.GetProperty("generation").GetUInt64();
            windows = Read<ListedWindow[]>(data.GetProperty("windows"));
            Render();
        }

        private async Task LoadApps()
        {
            appsLoaded = false;
            apps = [];
            Render();
            apps = Read<Bookmark[]>(await Call(new { op = "orbit.apps", requested = true }));
            appsLoaded = true;
            Render();
        }

        private async Task LoadOlder()
        {
            older = Read<OlderBookmark[]>(await Call(new { op = "orbit.older", requested = true }));
            if (older.Length == 0) host.Notify("No older bookmarks found in this profile.");
            Render();
        }

        private async Task RemoveOlder(OlderBookmark old)
        {
            if (!await Confirm("Forget this older entry?", $"{old.Name}\n{old.Path}\nNo app or verified bookmark will change.", "Forget")) return;
            older = Read<OlderBookmark[]>(await Call(new { op = "orbit.removeOlder", name = old.Name, path = old.Path,
                stamp = old.Stamp, requested = true, confirmed = true }));
            Render();
        }

        private async Task Remove(Bookmark app)
        {
            if (!await Confirm("Remove this bookmark?", $"{app.Name}\n{app.Path}\nThis does not remove the application.", "Remove")) return;
            apps = Read<Bookmark[]>(await Call(new { op = "orbit.removeApp", original = app.Path, requested = true, confirmed = true }));
            Render();
        }

        private async Task<Bookmark?> Pick(string? expected)
        {
            if (host.hostIndex != ToolPage("orbit")) return null;
            var result = await Call(new { op = "orbit.pick", requested = true, confirmed = true, expected, owner = host.Hwnd.ToInt64() });
            return result.ValueKind == JsonValueKind.Null ? null : Read<Bookmark>(result);
        }

        private async Task Edit(Bookmark? original = null, string? expected = null, string? label = null)
        {
            if (!appsLoaded) await LoadApps();
            if (original == null && apps.Length >= 64) throw new InvalidOperationException("Remove a bookmark before adding another.");
            if (expected != null && !await Confirm("Verify this app?", $"{expected}\n\nChoose this exact .exe in the picker to verify the complete application. Nothing will start.", "Choose .exe")) return;
            var chosen = original ?? await Pick(expected);
            if (chosen == null) return;
            bool replace = original == null;
            var name = LineField("Bookmark label", label ?? chosen.Name, 48);
            int count = apps.Length + (original == null ? 1 : 0);
            var position = NumberField("Position in list", original == null ? count : Array.IndexOf(apps, original) + 1, 1, count);
            var path = Body(chosen.Path);
            var repick = Command("Choose .exe again…", async () =>
            {
                if (await Pick(expected) is not Bookmark next) return;
                chosen = next;
                replace = true;
                path.Text = next.Path;
            });
            var save = Command("Save bookmark…", async () =>
            {
                if (!await Confirm(original == null ? "Save this trusted app?" : "Update this bookmark?",
                    $"{name.Text.Trim()}\n{chosen.Path}\n\nThe full application fingerprint and path are protected for this Windows account. Nothing will start.", "Save")) return;
                apps = Read<Bookmark[]>(await Call(new { op = "orbit.saveApp", original = original?.Path,
                    name = name.Text, position = Number(position), path = chosen.Path, replace, requested = true, confirmed = true }));
                query.Text = "";
                Back();
                host.Notify("Bookmark saved. No application was started.", InfoBarSeverity.Success);
            }, true);
            var cancel = Command("Cancel", async () =>
            {
                await Call(new { op = "orbit.cancelApp", requested = true });
                Back();
            });
            Show(Card(Stack(Heading(original == null ? "New bookmark" : "Edit bookmark"), Columns(name, position),
                path, repick, Body("Only save apps you trust. After an update, choose the .exe again to verify its new contents."),
                Bar(save, cancel))));
        }

        private async Task Launch(Bookmark app)
        {
            if (!await Confirm("Check this bookmark?", $"{app.Name}\n{app.Path}\n\nVerify the complete .exe and check for running instances. This step will not launch anything.", "Check")) return;
            await Call(new { op = "orbit.reviewLaunch", path = app.Path, requested = true, confirmed = true });
            if (!await Confirm("Start this trusted app?", $"{app.Name}\n{app.Path}\n\nThe application will be checked again. Only an unchanged app that is not already running will start. No arguments will be passed.", "Launch once"))
            {
                await Call(new { op = "orbit.cancelApp", requested = true });
                return;
            }
            await Call(new { op = "orbit.launch", path = app.Path, requested = true, confirmed = true });
            host.Notify("Launch requested. Choose List windows to refresh.", InfoBarSeverity.Success);
        }
    }
}
