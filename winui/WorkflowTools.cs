using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private static readonly Dictionary<string, MainWindow> workspaces = [];

    private static bool IsWorkspace(string tool) => tool is "orbit" or "peek" or "batch" or "images"
        or "recall" or "lens" or "awake" or "locks" or "finder" or "devtools" or "canvas" or "spec"
        or "dock" or "scenes" or "gesture" or "pointer" or "mosaic";

    private async Task OpenWorkspaceAsync(string key, InputBatch? batch = null)
    {
        if (!IsWorkspace(key)) throw new InvalidOperationException("Choose a workspace tool.");
        if (workspaces.TryGetValue(key, out var existing))
        {
            if (batch != null) throw new InvalidOperationException("Close that workspace first or drop the files into its window.");
            if (existing.hostClosing || existing.hostCheckingClose || existing.hostDialog) throw new InvalidOperationException("Finish the review in the open workspace first.");
            if (IsIconic(existing.Hwnd)) ShowWindowAsync(existing.Hwnd, 9);
            existing.Activate();
            existing.GoTo(ToolPage(key));
        }
        else
        {
            var view = new MainWindow { Title = $"{NamedTool(key).Name}   ·   Rusty PowerToys" };
            if (batch != null) view.toolInputs[key] = batch;
            view.Root.Loaded += Ready;
            void Ready(object sender, RoutedEventArgs args)
            {
                view.Root.Loaded -= Ready;
                // Only the original window should offer the process's launch inputs.
                view.HostInputs.IsOpen = false;
                view.GoTo(ToolPage(key));
            }
            view.Closed += (_, _) => workspaces.Remove(key);
            workspaces[key] = view;
            try { view.Activate(); }
            catch { workspaces.Remove(key); throw; }
        }
        if (rememberTools) await SetLauncherAsync(new { op = "launcher.used", requested = true, tool = key });
    }

    private FrameworkElement SmartPaste()
    {
        var input = Editor("Compose", "Paste or type Markdown or plain text, or insert your selection from Private copies.");
        var output = Editor("Plain-text fallback", "Choose a destination and preview it.", true);
        var target = Choice("Destination", "Outlook", "Word", "Excel", "Markdown", "Teams", "Plain text");
        var status = Body("Office destinations can include formatted text. Excel converts tables into rows and columns.");
        int version = 0;
        bool dirty = false;
        JsonElement? preview = null;
        unsavedChecks.Add(() => dirty && input.Text.Length > 0);
        var copy = ActionButton("Copy for destination…", async () =>
        {
            if (preview is not JsonElement data) throw new InvalidOperationException("Preview the current text first.");
            if (!await ConfirmAsync($"Copy for {data.GetProperty("target")}?",
                "Replace the clipboard with the reviewed result. Windows cloud sync and clipboard history are disabled for this copy. No keystrokes are sent.", "Copy")) return;
            var package = new DataPackage();
            package.SetText(data.GetProperty("plain").ToString());
            if (data.GetProperty("html").GetString() is string html)
                package.SetHtmlFormat(HtmlFormatHelper.CreateHtmlFormat(html));
            if (!Clipboard.SetContentWithOptions(package, new ClipboardContentOptions { IsAllowedInHistory = false, IsRoamable = false }))
                throw new InvalidOperationException("The clipboard is busy. Please try again.");
            Clipboard.Flush();
            Notify("Copied. Switch to the destination and paste when ready.", InfoBarSeverity.Success);
        });
        void Invalidate()
        {
            ++version;
            preview = null;
            copy.IsEnabled = false;
            output.Text = "";
        }
        Invalidate();
        input.TextChanging += (_, _) => { dirty = true; Invalidate(); };
        target.SelectionChanged += (_, _) => Invalidate();
        var prepare = ActionButton("Preview", async () =>
        {
            int request = version;
            var data = await CallAsync(new { op = "paste.preview", text = input.Text, destination = target.SelectedIndex });
            if (version != request) return;
            preview = data;
            output.Text = data.GetProperty("plain").ToString();
            status.Text = data.GetProperty("tables").GetBoolean() ? "Tables only, tab-separated. Prose has been omitted."
                : data.GetProperty("html").GetString() == null ? "Plain text only" : "Formatted HTML plus the plain text below. External content is not loaded.";
            copy.IsEnabled = true;
        }, true);
        var clear = ActionButton("Clear", async () =>
        {
            if (dirty && input.Text != "" && !await ConfirmAsync("Discard text?", "The current composition will be lost.", "Discard")) return;
            input.Text = "";
            dirty = false;
        });
        return Scroll(Card(Stack(target, status, RustyUi.Pair(input, output, 610), Bar(prepare, copy, clear))),
            PrivateCopies(input, () => dirty = false));
    }

    private FrameworkElement ToolSets()
    {
        var name = LineField("New set name", limit: 48);
        var members = new ListView { SelectionMode = ListViewSelectionMode.Multiple, Height = 348 };
        AutomationProperties.SetName(members, "Select up to twelve tools");
        var catalog = Tools.Where(tool => tool.Key != "sets").ToArray();
        var choices = new Dictionary<string, ListViewItem>();
        foreach (var tool in catalog)
        {
            bool workspace = IsWorkspace(tool.Key);
            var icon = new FontIcon { Glyph = tool.Glyph, FontSize = 15, Foreground = Accent };
            var marker = new FontIcon { Glyph = "\uE8A7", FontSize = 14, Visibility = ShowIf(workspace) };
            if (workspace) ToolTipService.SetToolTip(marker, "Supports a separate window");
            var item = new ListViewItem { Tag = tool.Key, Content = Row(icon, Body(tool.Name), marker), Style = StyleFor("ResultItem") };
            AutomationProperties.SetName(item, workspace ? $"{tool.Name}, separate window available" : tool.Name);
            choices[tool.Key] = item;
            members.Items.Add(item);
        }
        var selection = Note("");
        var saved = Stack();
        var status = Body("Cycle through up to twelve tools here, or open up to six separate windows. Opening tools never runs their actions.");
        var savedSets = new Dictionary<string, string[]>(StringComparer.OrdinalIgnoreCase);
        string[] active = [];
        string[] SelectionKeys() => members.SelectedItems.Cast<ListViewItem>().Select(item => (string)item.Tag).ToArray();
        void Choose(string label, string[] keys)
        {
            name.Text = label;
            members.SelectedItems.Clear();
            foreach (string key in keys) members.SelectedItems.Add(choices[key]);
        }
        async Task OpenWindows(string[] selection)
        {
            if (selection.Length is < 1 or > 6 || !selection.All(IsWorkspace))
                throw new InvalidOperationException("Choose one to six tools marked with the separate-window icon.");
            string names = string.Join("\n", selection.Select(key => NamedTool(key).Name));
            if (!await ConfirmAsync("Open selected windows?", $"{names}\n\nOpen or bring forward these toolbox windows. They remain open independently. No utility actions will run.", "Open windows")) return;
            foreach (var key in selection) await OpenWorkspaceAsync(key);
        }
        void Switch(int direction)
        {
            if (active.Length == 0) return;
            int current = Array.FindIndex(active, key => ToolPage(key) == hostIndex);
            int i = current == -1 ? 0 : (current + direction + active.Length) % active.Length;
            GoTo(ToolPage(active[i]));
            Notify($"Tool set   ·   {i + 1}/{active.Length}   ·   Ctrl+Page Up / Page Down");
        }
        AddAccelerator(VirtualKey.PageUp, VirtualKeyModifiers.Control, () => Switch(-1));
        AddAccelerator(VirtualKey.PageDown, VirtualKeyModifiers.Control, () => Switch(1));
        var close = new Button { Content = "End active set", Visibility = Visibility.Collapsed };
        close.Click += (_, _) =>
        {
            active = [];
            status.Text = "No set is active.";
            close.Visibility = Visibility.Collapsed;
        };
        void Show(JsonElement data)
        {
            saved.Children.Clear();
            savedSets.Clear();
            foreach (var entry in data.EnumerateObject())
            {
                string title = entry.Name;
                string[] tools = entry.Value.EnumerateArray().Select(tool => tool.ToString()).ToArray();
                savedSets[title] = tools;
                var open = LocalButton("Cycle here", () =>
                {
                    active = tools;
                    close.Visibility = Visibility.Visible;
                    status.Text = $"Active: {title}   ·   Ctrl+Page Up / Page Down";
                    Switch(1);
                });
                var remove = ActionButton("Delete…", async () =>
                {
                    if (await ConfirmAsync("Delete this tool set?", title, "Delete"))
                        Show(await CallAsync(new { op = "set.delete", name = title, previous = tools, confirmed = true }));
                });
                var row = Stack(Heading(title), Body(string.Join(" • ", tools.Select(key => NamedTool(key).Name))),
                    Bar(open, LocalButton("Edit", () => Choose(title, tools)), remove));
                if (tools.Length <= 6 && tools.All(IsWorkspace))
                    row.Children.Add(ActionButton("Open windows…", () => OpenWindows(tools)));
                saved.Children.Add(Card(row));
            }
            if (saved.Children.Count == 0)
                saved.Children.Add(RustyUi.Empty("\uE8FD", "No saved sets", "Choose a preset or select tools and name your first set."));
        }
        var save = ActionButton("Save set", async () =>
        {
            string[] chosen = SelectionKeys();
            string title = name.Text.Trim();
            bool replace = savedSets.TryGetValue(title, out var previous);
            if (replace && !await ConfirmAsync("Replace this tool set?", title, "Replace")) return;
            Show(await CallAsync(new { op = replace ? "set.replace" : "set.add", name = title, members = chosen, previous, confirmed = true }));
            if (name.Text.Trim() != title || !SelectionKeys().SequenceEqual(chosen)) return;
            name.Text = "";
            members.SelectedItems.Clear();
        }, true);
        var refresh = ActionButton("Load saved sets", async () => Show(await CallAsync(new { op = "set.list" })));
        var windows = ActionButton("Open selected windows…", () => OpenWindows(SelectionKeys()));
        void Count()
        {
            var chosen = SelectionKeys();
            bool compatible = chosen.Length is > 0 and <= 6 && chosen.All(IsWorkspace);
            selection.Text = $"{chosen.Length} of 12 selected   ·   " + (chosen.Length > 12 ? "Remove tools before saving."
                : compatible ? "All can open in separate windows." : "For separate windows, choose up to six marked tools.");
            windows.IsEnabled = compatible;
        }
        members.SelectionChanged += (_, _) => Count();
        Count();
        var presets = Stack(Heading("Start with a preset"),
            Bar(LocalButton("Review a screenshot", () => Choose("Review a screenshot", ["canvas", "lens", "spec"])),
                LocalButton("Organize photos", () => Choose("Organize photos", ["peek", "batch", "images"])),
                LocalButton("Prepare a demo", () => Choose("Prepare a demo", ["awake", "pointer", "mosaic"]))));
        var compose = Card(Stack(name, selection, members, Bar(save, LocalButton("Clear", () => Choose("", []))), windows));
        compose.VerticalAlignment = VerticalAlignment.Top;
        var library = Stack(Bar(refresh, close), saved);
        saved.Children.Add(Note("Load your sets to cycle through tools, open workspace windows or edit a selection."));
        return Scroll(status, presets, RustyUi.Pair(compose, library, 735));
    }
}
