using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage.Pickers;
using Windows.Storage.Streams;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record InputBatch(string[] Paths, bool Folders);
    private readonly Dictionary<string, InputBatch> toolInputs = [];
    private readonly Dictionary<string, Action<InputBatch>> inputViews = [];
    private readonly List<string> stagedFiles = [];
    private readonly ListView trayFiles = new() { MaxHeight = 184, SelectionMode = ListViewSelectionMode.Multiple };
    private readonly StackPanel traySelection = Stack();
    private readonly Expander trayPanel = new()
    {
        HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch,
        VerticalAlignment = VerticalAlignment.Top
    };
    private bool choosingInputs;

    private static ScrollViewer Scroll(params FrameworkElement[] children) =>
        new() { Content = Stack(children), VerticalScrollBarVisibility = ScrollBarVisibility.Auto };

    private static TextBox LineField(string label, string initial = "", int limit = 256) => new()
    {
        Header = label, MaxLength = limit, Text = initial, IsSpellCheckEnabled = false, IsTextPredictionEnabled = false
    };

    private static NumberBox NumberField(string label, int initial, int min, int max) => new()
    {
        Header = label, Minimum = min, Maximum = max, Value = initial, SmallChange = 1,
        SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Compact
    };

    private static int Number(NumberBox box) =>
        double.IsInteger(box.Value) && box.Value >= box.Minimum && box.Value <= box.Maximum
            ? (int)box.Value : throw new InvalidOperationException($"Enter a whole number for {box.Header}.");

    private static string Picked(ComboBox box) => box.SelectedItem?.ToString()
        ?? throw new InvalidOperationException($"Choose {box.Header}.");

    private static async Task<BitmapImage> BitmapAsync(string png)
    {
        using var stream = new InMemoryRandomAccessStream();
        await FillStreamAsync(stream, png);
        var bitmap = new BitmapImage();
        await bitmap.SetSourceAsync(stream);
        return bitmap;
    }

    private static async Task FillStreamAsync(InMemoryRandomAccessStream stream, string base64)
    {
        using var writer = new DataWriter(stream);
        writer.WriteBytes(Convert.FromBase64String(base64));
        await writer.StoreAsync();
        writer.DetachStream();
        stream.Seek(0);
    }

    private async Task<bool> ReviewDialogAsync(string title, FrameworkElement content, string accept)
    {
        if (hostDialog || hostClosing || hostCheckingClose) return false;
        hostDialog = true;
        try
        {
            var prompt = new ContentDialog
            {
                Title = title, XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme,
                PrimaryButtonText = accept, CloseButtonText = "Cancel",
                Content = content, DefaultButton = ContentDialogButton.Close
            };
            return await prompt.ShowAsync() == ContentDialogResult.Primary;
        }
        finally { hostDialog = false; }
    }

    private void AcceptDrops()
    {
        Root.AllowDrop = true;
        Root.DragOver += (_, args) =>
        {
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            args.AcceptedOperation = DataPackageOperation.Copy;
            args.DragUIOverride.Caption = "Review local inputs";
            args.Handled = true;
        };
        Root.Drop += async (_, args) =>
        {
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            args.Handled = true;
            var deferral = args.GetDeferral();
            try
            {
                await GuardAsync(async () =>
                {
                    var inputs = await args.DataView.GetStorageItemsAsync();
                    await ReviewToolInputsAsync(inputs.Select(file => file.Path).ToArray());
                });
            }
            finally { deferral.Complete(); }
        };
    }

    private async Task PickInputsAsync(string? key, bool folders)
    {
        if (folders)
        {
            if (await OpenFolderAsync() is string path) await ReviewToolInputsAsync([path], key);
            return;
        }
        var picker = new FileOpenPicker();
        WinRT.Interop.InitializeWithWindow.Initialize(picker, Hwnd);
        picker.FileTypeFilter.Add("*");
        var files = await picker.PickMultipleFilesAsync();
        if (files.Count != 0) await ReviewToolInputsAsync(files.Select(file => file.Path).ToArray(), key);
    }

    private static ListViewItem InputRow(string path, string? detail = null)
    {
        string name = Path.GetFileName(Path.TrimEndingDirectorySeparator(path));
        var title = RustyUi.Cell(name.Length == 0 ? path : name);
        FrameworkElement header = detail == null ? title : RustyUi.Cells(
            (title, 1.4), (RustyUi.Cell(detail, numeric: true, muted: true), 1));
        var line = Stack(header, Note(path));
        line.Spacing = 2;
        var row = new ListViewItem { Tag = path, Content = line, Style = StyleFor("ResultItem") };
        AutomationProperties.SetName(row, detail == null ? path : $"{path}, {detail}");
        return row;
    }

    private void RefreshTray()
    {
        trayFiles.Items.Clear();
        foreach (var path in stagedFiles) trayFiles.Items.Add(InputRow(path));
        traySelection.Visibility = ShowIf(stagedFiles.Count > 0);
        trayPanel.Header = $"File tray   ·   {stagedFiles.Count}/128";
    }

    private FrameworkElement FileTray()
    {
        AutomationProperties.SetName(trayFiles, "Files in this session");
        var add = ActionButton("Add files", () => PickInputsAsync("tray", false));
        var remove = LocalButton("Remove selected", () =>
        {
            if (choosingInputs) return;
            foreach (var item in trayFiles.SelectedItems.Cast<ListViewItem>()) stagedFiles.Remove((string)item.Tag);
            RefreshTray();
        });
        remove.IsEnabled = false;
        trayFiles.SelectionChanged += (_, _) => remove.IsEnabled = trayFiles.SelectedItems.Count != 0;
        var clear = LocalButton("Clear tray", () =>
        {
            if (choosingInputs) return;
            stagedFiles.Clear();
            RefreshTray();
        });
        var review = ActionButton("Send all to a tool…", () => ReviewToolInputsAsync(stagedFiles.ToArray(), fromTray: true), true);
        traySelection.Children.Add(trayFiles);
        traySelection.Children.Add(Bar(remove, clear));
        traySelection.Children.Add(review);
        trayPanel.Content = Stack(Note("Drop files or add them here to reuse them in this window. Removing paths leaves files and existing tool selections untouched."),
            add, traySelection);
        RefreshTray();
        return trayPanel;
    }

    private async Task ReviewToolInputsAsync(string[] paths, string? requiredTool = null, bool fromTray = false)
    {
        if (choosingInputs || hostDialog || hostCheckingClose || activeOperations > 0)
            throw new InvalidOperationException("Finish or stop the current review or operation before selecting inputs.");
        int limit = requiredTool == "integrity" ? 256 : 128;
        if (paths.Length < 1 || paths.Length > limit || paths.Any(string.IsNullOrWhiteSpace))
            throw new InvalidOperationException($"Choose 1–{limit} local files or up to 8 local folders.");
        choosingInputs = true;
        try
        {
            var tray = await CallAsync(new { op = "file.tray", paths, tool = requiredTool });
            var entries = tray.GetProperty("rows").EnumerateArray().ToArray();
            bool folders = entries[0].GetProperty("folder").GetBoolean();
            var choices = tray.GetProperty("tools").EnumerateArray().Select(k => NamedTool(k.ToString()))
                .Where(t => requiredTool == null || t.Key == requiredTool).ToArray();
            bool canStage = !fromTray && !folders && (requiredTool is null or "tray");
            if (!canStage && choices.Length == 0)
                throw new InvalidOperationException("This tool cannot use the whole selection. Check the file types, count and size.");
            string? current = hostIndex > 0 ? Tools[hostIndex - 1].Key : null;
            var names = choices.Select(tool => tool.Name).ToList();
            if (canStage) names.Add("Add to file tray");
            var choose = Choice("Use in", names.ToArray());
            choose.SelectedIndex = Math.Max(0, Array.FindIndex(choices, t => t.Key == current));
            var lines = new ListView { MaxHeight = 190, SelectionMode = ListViewSelectionMode.None };
            AutomationProperties.SetName(lines, "All selected inputs");
            foreach (var file in entries)
            {
                string detail = folders ? "Folder" : $"{file.GetProperty("bytes").GetUInt64():N0} bytes";
                lines.Items.Add(InputRow(file.GetProperty("path").ToString(), detail));
            }
            var message = Body("");
            var detach = new CheckBox { Content = "Use a new workspace window" };
            void Update()
            {
                bool stage = choose.SelectedIndex == choices.Length;
                detach.Visibility = ShowIf(!stage && choose.SelectedIndex >= 0 && requiredTool == null && IsWorkspace(choices[choose.SelectedIndex].Key));
                if (detach.Visibility == Visibility.Collapsed) detach.IsChecked = false;
                message.Text = stage ? "Add these paths to this session’s file tray. No files will be modified."
                    : "Set this tool’s selection only. Existing drafts are not opened or changed. No tool will run.";
            }
            choose.SelectionChanged += (_, _) => Update();
            Update();
            var review = Scroll(choose, lines, detach, message);
            review.MaxHeight = Math.Max(180, Root.ActualHeight * .55);
            if (!await ReviewDialogAsync($"Review {paths.Length} {(folders ? "folder" : "file")}{(paths.Length == 1 ? "" : "s")}",
                review, "Use selection")) return;
            if (choose.SelectedIndex == choices.Length)
            {
                string[] merged = stagedFiles.Concat(paths).Distinct(StringComparer.OrdinalIgnoreCase).ToArray();
                await CallAsync(new { op = "file.tray", paths = merged, tool = "tray" });
                stagedFiles.Clear();
                stagedFiles.AddRange(merged);
                RefreshTray();
                trayPanel.IsExpanded = true;
                GoTo(0);
                toolboxScroll.ChangeView(null, 0, null, true);
                return;
            }
            string tool = choices[choose.SelectedIndex].Key;
            await CallAsync(new { op = "file.tray", paths, tool });
            if (hostClosing || activeOperations > 0) return;
            var selection = new InputBatch(paths, folders);
            if (detach.IsChecked == true)
            {
                await OpenWorkspaceAsync(tool, selection);
                return;
            }
            toolInputs[tool] = selection;
            if (inputViews.TryGetValue(tool, out var show)) show(selection);
            GoTo(ToolPage(tool));
        }
        finally { choosingInputs = false; }
    }

    private InputBatch Selection(string key) => toolInputs.TryGetValue(key, out var inputs)
        ? inputs : throw new InvalidOperationException("Choose inputs for this tool first.");

    private Border InputPicker(string key, string hint, Action? changed = null)
    {
        var summary = Body(hint);
        var paths = new ListView { MaxHeight = 186, SelectionMode = ListViewSelectionMode.None };
        AutomationProperties.SetName(paths, "Selected paths");
        var details = new Expander
        {
            Content = paths, Visibility = Visibility.Collapsed, HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch
        };
        details.Expanding += (_, _) =>
        {
            if (paths.Items.Count == 0 && toolInputs.TryGetValue(key, out var selection))
                foreach (var path in selection.Paths) paths.Items.Add(InputRow(path));
        };
        var buttons = Bar();
        if (key != "finder") buttons.Children.Add(ActionButton("Choose files", () => PickInputsAsync(key, false)));
        if (key is "finder" or "locks" or "peek") buttons.Children.Add(ActionButton("Choose folder", () => PickInputsAsync(key, true)));
        var clear = new Button { Content = "Clear selection", IsEnabled = false };
        clear.Click += (_, _) =>
        {
            if (activeOperations > 0) return;
            toolInputs.Remove(key);
            clear.IsEnabled = details.IsExpanded = false;
            details.Visibility = Visibility.Collapsed;
            paths.Items.Clear();
            summary.Text = hint;
            ToolTipService.SetToolTip(summary, null);
            changed?.Invoke();
        };
        buttons.Children.Add(clear);
        void Show(InputBatch batch)
        {
            clear.IsEnabled = true;
            paths.Items.Clear();
            details.IsExpanded = false;
            details.Visibility = ShowIf(batch.Paths.Length > 1);
            details.Header = $"Review all {batch.Paths.Length} paths";
            summary.Text = batch.Paths.Length == 1 ? batch.Paths[0] :
                $"{batch.Paths.Length} {(batch.Folders ? "folders" : "files")}   ·   {Path.GetFileName(batch.Paths[0])} and {batch.Paths.Length - 1} more";
            ToolTipService.SetToolTip(summary, string.Join("\n", batch.Paths.Take(12)));
        }
        inputViews[key] = batch => { Show(batch); changed?.Invoke(); };
        if (toolInputs.TryGetValue(key, out var previous)) Show(previous);
        return Card(Stack(summary, buttons, details));
    }

    private async Task<bool> ExportAsync(string suggested, string extension, Func<string, string, Task<JsonElement>> write)
    {
        var folder = await OpenFolderAsync();
        if (folder == null) return false;
        var file = LineField("File name", $"{suggested}.{extension}");
        if (!await ReviewDialogAsync("Create a new file?", Stack(Body(folder), file,
            Caption($"Use .{extension}. No existing file will be replaced.")), "Create")) return false;
        await WhileBusyAsync(async () =>
        {
            var saved = await write(folder, file.Text);
            Notify($"Created {saved}", InfoBarSeverity.Success);
        });
        return true;
    }

    private Task<bool> ExportTextAsync(string name, string text, string extension = "txt") =>
        ExportAsync(name, extension, (folder, filename) => CallAsync(new { op = "file.write", text, folder, filename, confirmed = true }));
}
