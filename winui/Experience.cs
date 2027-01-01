using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record Tool(string Key, string Name, string Glyph, string Group, string Summary, string Keywords);

    private static readonly Tool[] Tools =
    [
        new("board", "Window board", "\uE8A9", "Desktop", "Pin a window or snap it to one of 15 zones.", "layout move on top work area display monitor"),
        new("mixer", "Pixel mixer", "\uE790", "Images", "Sample one pixel and compare two colors.", "contrast WCAG pick hex CSS rgb hsl"),
        new("bench", "Text bench", "\uE8D2", "Typing", "Clean, deduplicate and reorder lines.", "case sort duplicate spaces paste trim reverse"),
        new("ruler", "Point ruler", "\uE7AD", "Images", "Measure screen distance, offsets and direction.", "pixels angle coordinates"),
        new("accents", "Quick accents", "\uED25", "Typing", "Build a phrase with special letters and symbols.", "math currency arrows unicode diacritics"),
        new("guide", "Shortcut guide", "\uE765", "Typing", "Find a Windows shortcut by task or key.", "keyboard hotkeys combinations"),
        new("templates", "New from template", "\uE8A5", "Files", "Create a document from a reusable text blueprint.", "new file author date time notes"),
        new("registry", "Registry preview", "\uE74C", "System", "Inspect proposed registry edits without applying them.", "reg key value dword delete"),
        new("hosts", "Hosts workbench", "\uE774", "System", "Edit a copy and find duplicate or conflicting addresses.", "network alias hostname ip"),
        new("path", "Command lookup", "\uE756", "System", "Check local PATH entries and command matches.", "environment executable folder duplicate"),
        new("profiles", "Environment profiles", "\uE713", "System", "Review variables for one app launch.", "env process override temporary"),
        new("integrity", "Verify downloads", "\uE73E", "Files", "Compare checksums or hash a queue of files.", "sha256 sha512 integrity digest"),
        new("peek", "Quick preview", "\uE890", "Files", "Inspect files, media and folders without editing.", "peek hex image pdf zoom word office svg audio video zip table"),
        new("locks", "File locks", "\uE72E", "Files", "Find apps holding selected files or folders open.", "locksmith restart manager unlock process"),
        new("batch", "Bulk rename", "\uE8AC", "Files", "Chain rules, correct photo dates and undo changes.", "sequence organize exif replace"),
        new("images", "Image resizer", "\uE91B", "Images", "Resize and convert photos into new copies.", "jpeg png webp bmp tiff gif fit batch alpha quality"),
        new("finder", "File finder", "\uE8B7", "Files", "Search selected folders by path fragments.", "fuzzy recursive glob filter"),
        new("devtools", "Developer bench", "\uE943", "System", "Explore data, math, text and web tools.", "dev tools json xml csv base64 qr code uuid regex yaml"),
        new("lens", "Text extractor", "\uE8A1", "Images", "Read text, tables and QR codes from a selected region.", "ocr capture image"),
        new("canvas", "Screenshot studio", "\uE70F", "Images", "Crop, cover and annotate a screenshot or image.", "paint markup privacy redact export pen arrow label rotate jpeg"),
        new("spec", "Design inspector", "\uE71E", "Images", "Compare pixels, spacing, runs of color and contrast.", "measure sample zoom screenshot"),
        new("recall", "Smart paste", "\uE77F", "Typing", "Compose snippets and format for Office or chat.", "paste clipboard markdown excel teams outlook"),
        new("focus", "Focus blocks", "\uE823", "Workflow", "Run a sequence of timed work and break blocks.", "timer rest interval pomodoro"),
        new("awake", "Keep awake", "\uE7E8", "System", "Hold idle sleep for a timer or a running app.", "display presentation power battery"),
        new("sets", "Tool sets", "\uE8FD", "Workflow", "Save groups of tools and switch between them.", "bundle workflow workspace project"),
        new("zones", "Zone editor", "\uE8A9", "Desktop", "Preview a custom grid and arrange several windows.", "snap layout multiple display"),
        new("displays", "Display map", "\uE7F4", "System", "Compare display geometry and work areas.", "monitor resolution coordinates"),
        new("jump", "Mouse jump", "\uE8B0", "Desktop", "Choose a precise pointer destination across displays.", "cursor locate point"),
        new("orbit", "Quick launch", "\uE721", "Workflow", "Find apps, switch windows and restore saved workspaces.", "launcher run search switch orbit project layout group"),
        new("dock", "Desk profiles", "\uE7F4", "Desktop", "Compare and restore saved windows and output levels.", "dock monitor volume audio workspace"),
        new("scenes", "Appearance", "\uE771", "Desktop", "Preview and apply wallpaper scenes with recovery.", "schedule background monitor pictures"),
        new("gesture", "Mouse gestures", "\uE962", "Desktop", "Train and match strokes on a gesture pad.", "bindings trigger pointer shape"),
        new("pointer", "Pointer effects", "\uE7C9", "Desktop", "Preview cursor trails and time a desktop highlight.", "mouse trail overlay"),
        new("mosaic", "Live crops", "\uE7B9", "Desktop", "Pin a live area from a selected window.", "picture in picture crop mosaic thumbnail"),
    ];

    private readonly TextBox toolQuery = SearchBox("Find a tool or describe a task   ·   Ctrl+K");
    private readonly ComboBox toolGroup = new() { MinWidth = 116 };
    private readonly CheckBox pinnedOnly = new() { Content = "Pinned only" };
    private readonly CheckBox workspaceOnly = new() { Content = "Own window" };
    private readonly ScrollViewer toolboxScroll = new();
    private readonly StackPanel matches = Stack();
    private readonly TextBlock matchCount = Note("Loading favorites…");
    private HashSet<string> favorites = [];
    private bool savingFavorites;
    private int firstMatch;
    private readonly Dictionary<string, TextBox> toolSearches = [];
    private readonly List<Func<bool>> unsavedChecks = [];
    private readonly List<Func<bool>> liveChecks = [];
    private readonly List<Action> cleanup = [];
    private int activeOperations;
    private Action? pauseMedia;

    private static Brush Accent => (Brush)Application.Current.Resources["PreviewAccent"];
    private static Brush Tint => (Brush)Application.Current.Resources["PreviewTint"];

    private static TextBox SearchBox(string hint)
    {
        var box = new TextBox { PlaceholderText = hint, MaxLength = 180, IsSpellCheckEnabled = false, IsTextPredictionEnabled = false };
        AutomationProperties.SetName(box, hint);
        return box;
    }

    private static TextBlock Body(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap };

    private static TextBlock Note(string text) => new()
    {
        Text = text, Style = StyleFor("Caption"), TextWrapping = TextWrapping.Wrap, TextTrimming = TextTrimming.None
    };

    private static StackPanel Stack(params FrameworkElement[] children)
    {
        var panel = new StackPanel { Spacing = 10 };
        foreach (var child in children) panel.Children.Add(child);
        return panel;
    }

    private static Panel Bar(params FrameworkElement[] children) => RustyUi.Toolbar(children);

    private static Grid Columns(params FrameworkElement[] children) => RustyUi.Tiles(children, 168, children.Length);

    private static Grid WithActions(FrameworkElement content, FrameworkElement actions)
    {
        var grid = new Grid { ColumnSpacing = 6 };
        grid.ColumnDefinitions.Add(new());
        grid.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        grid.Children.Add(content);
        Grid.SetColumn(actions, 1);
        grid.Children.Add(actions);
        return grid;
    }

    private static ScrollViewer ListWorkspace(FrameworkElement listing, ListView list, FrameworkElement details,
        double breakpoint, double leftWeight)
    {
        listing.VerticalAlignment = details.VerticalAlignment = VerticalAlignment.Top;
        var layout = RustyUi.Pair(listing, details, breakpoint, leftWeight);
        var surface = new ScrollViewer { Content = layout };
        surface.SizeChanged += (_, e) =>
        {
            list.MaxHeight = e.NewSize.Width < breakpoint ? 210 : Math.Max(250, e.NewSize.Height - 168);
        };
        return surface;
    }

    private static Grid Below(FrameworkElement header, FrameworkElement content)
    {
        var grid = new Grid { RowSpacing = 12 };
        grid.RowDefinitions.Add(new() { Height = GridLength.Auto });
        grid.RowDefinitions.Add(new());
        Grid.SetRow(content, 1);
        grid.Children.Add(header);
        grid.Children.Add(content);
        return grid;
    }

    private static Button LocalButton(string text, Action action)
    {
        var button = new Button { Content = text };
        button.Click += (_, _) => action();
        return button;
    }

    private Task CopyAsync(string text)
    {
        if (text.Length == 0)
        {
            Notify("Nothing to copy. Clipboard unchanged.");
            return Task.CompletedTask;
        }
        var package = new DataPackage();
        package.SetText(text);
        if (!Clipboard.SetContentWithOptions(package, new ClipboardContentOptions { IsAllowedInHistory = false, IsRoamable = false }))
            throw new InvalidOperationException("Clipboard busy. Please try again.");
        Clipboard.Flush();
        Notify("Copied to the clipboard.", InfoBarSeverity.Success);
        return Task.CompletedTask;
    }

    private void BuildPages()
    {
        toolGroup.ItemsSource = new[] { "All tools", "Desktop", "Files", "Images", "Typing", "System", "Workflow" };
        toolGroup.SelectedIndex = 0;
        AutomationProperties.SetName(toolGroup, "Tool category");
        ToolTipService.SetToolTip(workspaceOnly, "Show tools that can open in a separate workspace window");
        toolQuery.TextChanged += (_, _) => ShowMatches(true);
        toolGroup.SelectionChanged += (_, _) => ShowMatches(true);
        pinnedOnly.Click += (_, _) => ShowMatches(true);
        workspaceOnly.Click += (_, _) => ShowMatches(true);
        toolQuery.KeyDown += (_, e) =>
        {
            if (e.Key == VirtualKey.Enter && firstMatch > 0)
            {
                e.Handled = true;
                GoTo(firstMatch);
            }
        };
        var filters = RustyUi.Pair(toolQuery, Bar(toolGroup, pinnedOnly, workspaceOnly), 735, 1.08);
        var support = RustyUi.Pair(FileTray(), LauncherPreferences(), 720);
        toolboxScroll.Content = Stack(support, matches);
        var home = Below(Stack(filters, matchCount), toolboxScroll);
        AddPage("Toolbox", "\uE80A", home, LoadFavoritesAsync,
            Bar(ActionButton("Choose files", () => PickInputsAsync(null, false)), ActionButton("Choose folder", () => PickInputsAsync(null, true))));
        BuildBoard();
        BuildMixer();
        BuildBench();
        BuildRuler();
        BuildAccents();
        BuildGuide();
        for (int i = 6; i < Tools.Length; i++) AddUtility(i);
        ReceivePathsAsync = paths => ReviewToolInputsAsync(paths);
        AcceptDrops();
        ShowMatches();
        AddAccelerator(VirtualKey.K, VirtualKeyModifiers.Control, () =>
        {
            GoTo(0);
            toolQuery.Focus(FocusState.Keyboard);
            toolQuery.SelectAll();
        });
        AddAccelerator(VirtualKey.F, VirtualKeyModifiers.Control, () =>
        {
            TextBox? search = hostIndex switch
            {
                0 => toolQuery, 1 => windowQuery, 5 => symbolQuery, 6 => shortcutQuery,
                > 0 => toolSearches.GetValueOrDefault(Tools[hostIndex - 1].Key), _ => null
            };
            search?.Focus(FocusState.Keyboard);
        });
        CanClosePreviewAsync = CheckCloseAsync;
    }

    private static int ToolPage(string key) => Array.FindIndex(Tools, tool => tool.Key == key) + 1;
    private static Tool NamedTool(string key) => Tools[ToolPage(key) - 1];

    private void AddUtility(int index)
    {
        string key = Tools[index].Key;
        var pane = new Grid();
        AddTool(index, pane, show: () =>
        {
            if (pane.Children.Count != 0) return Task.CompletedTask;
            FrameworkElement view = key switch
            {
                "templates" or "registry" or "hosts" or "profiles" => DocumentTool(key),
                "path" => CommandLookup(),
                "integrity" => HashFiles(),
                "peek" => FilePeek(),
                "locks" => FileLocks(),
                "batch" or "images" => BatchTool(key),
                "finder" => FileFinder(),
                "devtools" => DeveloperBench(),
                "lens" or "canvas" or "spec" => PictureTool(key),
                "recall" => SmartPaste(),
                "focus" => FocusBlocks(),
                "awake" => KeepAwake(),
                "sets" => ToolSets(),
                "zones" => ZoneEditor(),
                "displays" or "jump" => DisplayMap(key),
                "orbit" => QuickLaunch(),
                "dock" => DeskProfiles(),
                "scenes" => Appearance(),
                "gesture" => GesturePad(),
                "pointer" => PointerEffects(),
                "mosaic" => LiveCrops(),
                _ => throw new InvalidOperationException("Unknown utility.")
            };
            pane.Children.Add(view);
            return Task.CompletedTask;
        });
    }

    private async Task WhileBusyAsync(Func<Task> action)
    {
        ++activeOperations;
        try { await action(); }
        finally { --activeOperations; }
    }

    private void AddTool(int index, FrameworkElement view, UIElement? commands = null, Func<Task>? show = null)
    {
        var tool = Tools[index];
        AddPage(tool.Name, tool.Glyph, view, async () =>
        {
            CancelPick();
            if (tool.Key != "peek") pauseMedia?.Invoke();
            if (show != null) await show();
            if (rememberTools) await SetLauncherAsync(new { op = "launcher.used", requested = true, tool = tool.Key });
        }, commands);
    }

    private async Task CheckFavoritesAsync(object request)
    {
        var data = await CallAsync(request);
        favorites = data.EnumerateArray().Select(value => value.ToString()).ToHashSet();
        ShowMatches();
    }

    private async Task LoadFavoritesAsync()
    {
        CancelPick();
        pauseMedia?.Invoke();
        await CheckFavoritesAsync(new { op = "favorites" });
        if (registeredKeys == null) await SetLauncherAsync(new { op = "launcher.load", requested = true });
    }

    private async Task ToggleFavoriteAsync(Tool item)
    {
        if (savingFavorites) return;
        savingFavorites = true;
        try { await CheckFavoritesAsync(new { op = "favorite", tool = item.Key, pinned = !favorites.Contains(item.Key) }); }
        finally { savingFavorites = false; }
    }

    private Button ToolLink(Tool tool)
    {
        int page = ToolPage(tool.Key);
        var title = Heading(tool.Name);
        title.TextWrapping = TextWrapping.Wrap;
        var context = Note(page < 9 ? $"{tool.Group}   ·   Ctrl+{page + 1}" : tool.Group);
        var name = Stack(title, context);
        name.Spacing = 1;
        var icon = new FontIcon { Glyph = tool.Glyph, FontSize = 20, Foreground = Accent };
        var arrow = new FontIcon { Glyph = "\uE76C", FontSize = 12 };
        var content = Stack(Row(icon, name, arrow), Note(tool.Summary));
        content.Spacing = 6;
        var open = new Button
        {
            Content = content, Style = StyleFor("SubtleButtonStyle"), Padding = new Thickness(9, 6, 9, 6),
            HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch,
            VerticalAlignment = VerticalAlignment.Stretch, VerticalContentAlignment = VerticalAlignment.Top
        };
        open.Click += (_, _) => GoTo(page);
        AutomationProperties.SetName(open, $"Open {tool.Name}");
        AutomationProperties.SetHelpText(open, $"{context.Text}. {tool.Summary}");
        return open;
    }

    private FrameworkElement ToolTile(Tool tool)
    {
        bool pinned = favorites.Contains(tool.Key);
        var pin = IconButton(pinned ? "\uE77A" : "\uE718", $"{(pinned ? "Unpin" : "Pin")} {tool.Name}");
        if (pinned) pin.Background = Tint;
        pin.Click += async (_, _) => await GuardAsync(() => ToggleFavoriteAsync(tool));
        var actions = Stack(pin);
        actions.Spacing = 3;
        if (IsWorkspace(tool.Key))
        {
            var detached = IconButton("\uE8A7", $"Open {tool.Name} in a separate window");
            detached.Click += async (_, _) => await GuardAsync(() => OpenWorkspaceAsync(tool.Key));
            actions.Children.Add(detached);
        }
        var tile = Card(WithActions(ToolLink(tool), actions));
        tile.Padding = new Thickness(6);
        return tile;
    }

    private void ResetToolFilters()
    {
        pinnedOnly.IsChecked = workspaceOnly.IsChecked = false;
        toolGroup.SelectedIndex = 0;
        toolQuery.Text = "";
        ShowMatches(true);
        toolQuery.Focus(FocusState.Keyboard);
    }

    private void ShowMatches(bool resetScroll = false)
    {
        matches.Children.Clear();
        var terms = toolQuery.Text.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
        var search = Tools.Where(tool => (toolGroup.SelectedIndex == 0 || tool.Group == toolGroup.SelectedItem?.ToString())
            && (pinnedOnly.IsChecked != true || favorites.Contains(tool.Key))
            && (workspaceOnly.IsChecked != true || IsWorkspace(tool.Key))
            && terms.All(term => $"{tool.Name} {tool.Group} {tool.Summary} {tool.Keywords}".Contains(term, StringComparison.CurrentCultureIgnoreCase)))
            .OrderByDescending(tool => favorites.Contains(tool.Key)).ToArray();
        firstMatch = search.Length == 0 ? 0 : ToolPage(search[0].Key);
        matchCount.Text = $"{search.Length} of {Tools.Length} tools   ·   {favorites.Count} pinned" +
            (search.Length > 0 ? $"   ·   Enter in search opens {search[0].Name}" : "");
        if (search.Length == 0)
        {
            matches.Children.Add(pinnedOnly.IsChecked == true && favorites.Count == 0
                ? RustyUi.Empty("\uE718", "No pinned tools yet", "Pin a tool to keep it at the start of your toolbox.")
                : RustyUi.Empty("\uE721", "No matching tools", "Try another task or include more categories and window types."));
            matches.Children.Add(LocalButton("Reset filters", ResetToolFilters));
        }
        else matches.Children.Add(RustyUi.Tiles(search.Select(ToolTile), 286, 3));
        matches.Children.Add(Note("Drop local files or folders to choose a tool. Selecting inputs never starts an operation. Window lists, screen capture and desktop actions require an explicit request."));
        if (resetScroll)
        {
            bool filtering = terms.Length > 0 || toolGroup.SelectedIndex > 0 || pinnedOnly.IsChecked == true || workspaceOnly.IsChecked == true;
            toolboxScroll.ChangeView(null, filtering ? matches.ActualOffset.Y : 0, null, true);
        }
    }

    private async Task<bool> CheckCloseAsync()
    {
        CancelPick();
        if (boardBusy || savingFavorites || picking || choosingInputs || activeOperations > 0)
        {
            Notify("Finish or stop the current operation before closing.");
            return false;
        }
        if ((source.Text.Length != 0 || phrase.Text.Length != 0 || unsavedChecks.Any(check => check()))
            && !await ConfirmAsync("Discard session edits?", "Text, unsaved pictures and drafts held only in this window will be lost. Export or copy anything you need before closing.", "Discard"))
            return false;
        if (liveChecks.Any(check => check()) &&
            !await ConfirmAsync("Stop active tools?", "Running timers, temporary effects and live views end when you close the toolbox.", "Stop and close"))
            return false;
        if (pinCount > 0)
        {
            try { await CallAsync(new { op = "release_all", confirmed = true }); }
            catch (PreviewException error)
            {
                return await ConfirmAsync("A window may stay pinned",
                    $"{error.Message}\n\nCancel to retry from Window board, or close without releasing all pins.", "Close anyway");
            }
        }
        return true;
    }

    partial void OnPreviewClosed()
    {
        CancelPick();
        benchDelay.Stop();
        foreach (var stop in cleanup) stop();
    }
}
