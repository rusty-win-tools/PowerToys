using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record BoardWindow(int Index, string Title, string State, string Size, bool External);
    private sealed record DisplayWork(string Name, int[] Work);

    private readonly TextBox windowQuery = SearchBox("Filter by window title   ·   Ctrl+F");
    private readonly ListView windowList = new() { MaxHeight = 500 };
    private readonly TextBlock boardStatus = Note("Refresh lists windows and displays once. Nothing is scanned in the background.");
    private readonly StackPanel boardEmpty = Stack();
    private readonly TextBlock selectedTitle = Label("Choose a window");
    private readonly TextBlock selectionInfo = Body("");
    private readonly TextBlock layoutInfo = Body("");
    private readonly ComboBox displayChoice = new() { Header = "Display", HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly ComboBox tileChoice = new() { Header = "Layout", HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly NumberBox inset = new()
    {
        Header = "Inset (px)", Minimum = 0, Maximum = 32, Value = 0, SmallChange = 1,
        SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Compact
    };
    private readonly Canvas layoutCanvas = new() { Height = 148 };
    private readonly Button placeWindow = new() { Content = "Place window" };
    private readonly Button pinWindow = new() { Content = "Keep on top" };
    private readonly Button undoMove = new() { Content = "Undo move" };
    private readonly Button releaseAll = new();
    private readonly StackPanel boardControls = new() { Spacing = 12, Visibility = Visibility.Collapsed };
    private BoardWindow[] windows = [];
    private DisplayWork[] displays = [];
    private HashSet<int> pins = [];
    private BoardWindow? selected => (windowList.SelectedItem as ListViewItem)?.Tag as BoardWindow;
    private int[]? target;
    private ulong? boardGeneration;
    private int pinCount, layoutVersion;
    private string undoTitle = "";
    private bool boardBusy, loadingBoard;

    private static int[] Coordinates(JsonElement item) => item.EnumerateArray().Select(p => p.GetInt32()).ToArray();
    private static string Position(int[] r) => $"{r[2]} × {r[3]} px  ·  x {r[0]}, y {r[1]}";

    private void BuildBoard()
    {
        var commands = Bar(ActionButton("Clear list", () => LoadBoardAsync(false)), ActionButton("Refresh  F5", () => LoadBoardAsync(true), true));
        AutomationProperties.SetName(windowList, "Desktop windows");
        placeWindow.Style = StyleFor("AccentButtonStyle");
        placeWindow.Click += async (_, _) => await GuardAsync(() => WindowActionAsync("place"));
        pinWindow.Click += async (_, _) => await GuardAsync(() => WindowActionAsync(selected is { } w && pins.Contains(w.Index) ? "release" : "pin"));
        undoMove.Click += async (_, _) => await GuardAsync(() => WindowActionAsync("undo"));
        releaseAll.Click += async (_, _) => await GuardAsync(() => WindowActionAsync("release_all"));
        var work = ActionButton("Copy displays", () => CopyAsync(string.Join("\r\n",
            displays.Select(d => $"{d.Name}  ·  x {d.Work[0]}, y {d.Work[1]}"))));
        selectedTitle.TextWrapping = TextWrapping.Wrap;
        boardControls.Children.Add(Card(Stack(selectedTitle, selectionInfo, pinWindow)));
        boardControls.Children.Add(Card(Stack(displayChoice, RustyUi.Pair(tileChoice, inset, 310, 1.65),
            RustyUi.Inset(layoutCanvas), layoutInfo, Bar(placeWindow, work))));
        boardControls.Children.Add(Note("Refresh after moving a window or changing displays. Windows applies placement requests asynchronously."));
        var sidebar = Stack(
            Bar(undoMove, releaseAll), boardControls,
            Note("Session pins are released on close. Moves stay in place unless you undo them."));
        var listing = Card(Stack(windowQuery, boardStatus, boardEmpty, windowList));
        windowQuery.TextChanged += (_, _) => FilterWindows();
        windowList.SelectionChanged += (_, _) => UpdateBoard();
        displayChoice.SelectionChanged += async (_, _) => await GuardAsync(PreviewLayoutAsync);
        tileChoice.SelectionChanged += async (_, _) => await GuardAsync(PreviewLayoutAsync);
        inset.ValueChanged += async (_, _) => await GuardAsync(PreviewLayoutAsync);
        layoutCanvas.SizeChanged += (_, _) => DrawLayout();
        AddTool(0, ListWorkspace(listing, windowList, sidebar, 730, 1.12), commands);
        AddAccelerator(VirtualKey.F5, VirtualKeyModifiers.None, async () =>
        {
            if (hostIndex == 1) await GuardAsync(() => LoadBoardAsync(true));
            else if (hostIndex == ToolPage("zones") && refreshZones != null) await GuardAsync(refreshZones);
        });
        FilterWindows();
        UpdateBoard();
    }

    private void ApplyWindowState(JsonElement status)
    {
        pins = Coordinates(status.GetProperty("pins")).ToHashSet();
        pinCount = status.GetProperty("count").GetInt32();
        undoTitle = status.GetProperty("undo").GetString() ?? "";
    }

    private void UpdateBoard()
    {
        var window = selected;
        selectedTitle.Text = window?.Title ?? "Choose a window";
        ToolTipService.SetToolTip(selectedTitle, selectedTitle.Text);
        selectionInfo.Text = window == null ? "Select a listed window to move or pin it."
            : window.State == "Normal" ? $"Last refresh: {window.Size} px"
            : $"{window.State}. Restore the window and refresh to move it.";
        bool owned = window != null && pins.Contains(window.Index);
        pinWindow.Content = owned ? "Release pin" : window?.External == true ? "Already on top" : "Keep on top";
        pinWindow.IsEnabled = !boardBusy && window != null && (owned || !window.External);
        placeWindow.IsEnabled = !boardBusy && window?.State == "Normal" && target != null;
        releaseAll.Content = $"Release all ({pinCount})";
        releaseAll.Visibility = ShowIf(pinCount > 0);
        undoMove.Visibility = ShowIf(undoTitle != "");
        ToolTipService.SetToolTip(undoMove, $"Restore {undoTitle}");
        undoMove.IsEnabled = releaseAll.IsEnabled = !boardBusy;
        boardControls.Visibility = ShowIf(boardGeneration != null);
    }

    private void FilterWindows()
    {
        int? prior = selected?.Index;
        windowList.Items.Clear();
        boardEmpty.Children.Clear();
        boardEmpty.Visibility = Visibility.Visible;
        windowList.Visibility = Visibility.Collapsed;
        if (boardGeneration == null)
        {
            if (!loadingBoard)
                boardEmpty.Children.Add(RustyUi.Empty("\uE8A9", "No windows listed", "Press F5 to choose a desktop window, then preview its position or keep it on top."));
            return;
        }
        string query = windowQuery.Text.Trim();
        foreach (var window in windows.Where(w => w.Title.Contains(query, StringComparison.CurrentCultureIgnoreCase)))
        {
            var status = pins.Contains(window.Index) ? "Pinned here" : window.External ? "Already on top" : window.State;
            var line = Stack(RustyUi.Cell(window.Title), RustyUi.Cells(
                (RustyUi.Cell(status, muted: true), 1), (RustyUi.Cell($"{window.Size} px", numeric: true, muted: true), 1.15)));
            line.Spacing = 2;
            var row = new ListViewItem { Tag = window, Content = line, Style = StyleFor("ResultItem") };
            AutomationProperties.SetName(row, $"{window.Title}, {status}, {window.Size} pixels");
            ToolTipService.SetToolTip(row, window.Title);
            windowList.Items.Add(row);
            if (window.Index == prior) windowList.SelectedItem = row;
        }
        int count = windowList.Items.Count;
        boardStatus.Text = $"{count} of {windows.Length} windows   ·   {displays.Length} {(displays.Length == 1 ? "display" : "displays")}";
        windowList.Visibility = ShowIf(count > 0);
        boardEmpty.Visibility = ShowIf(count == 0);
        if (count > 0) return;
        if (windows.Length == 0)
            boardEmpty.Children.Add(RustyUi.Empty("\uE8A9", "No eligible windows", "Open a desktop app with a visible title, then press F5."));
        else
        {
            boardEmpty.Children.Add(RustyUi.Empty("\uE721", "No matching titles", "Try a different title or clear the filter."));
            boardEmpty.Children.Add(LocalButton("Clear filter", () => { windowQuery.Text = ""; windowQuery.Focus(FocusState.Keyboard); }));
        }
    }

    private async Task LoadBoardAsync(bool scan)
    {
        if (boardBusy) return;
        boardBusy = loadingBoard = true;
        ++layoutVersion;
        boardGeneration = null;
        windows = [];
        displays = [];
        target = null;
        FilterWindows();
        boardStatus.Text = scan ? "Listing windows and displays…" : "Clearing the list…";
        UpdateBoard();
        try
        {
            if (!scan)
            {
                ApplyWindowState(await CallAsync(new { op = "clear" }));
                windowQuery.Text = "";
                boardStatus.Text = "List cleared. Refresh to start again. Existing pins and the last move can still be undone.";
                return;
            }
            var reply = await CallAsync(new { op = "refresh", host = Environment.ProcessId, requested = true });
            windows = reply.GetProperty("windows").EnumerateArray().Select(w => new BoardWindow(
                w.GetProperty("index").GetInt32(), w.GetProperty("title").ToString(),
                w.GetProperty("state").ToString(), w.GetProperty("size").ToString(), w.GetProperty("external").GetBoolean())).ToArray();
            displays = reply.GetProperty("displays").EnumerateArray().Select(d => new DisplayWork(
                d.GetProperty("name").ToString(), Coordinates(d.GetProperty("work")))).ToArray();
            int preset = Math.Max(0, tileChoice.SelectedIndex);
            displayChoice.ItemsSource = displays.Select(d => d.Name).ToArray();
            displayChoice.SelectedIndex = 0;
            tileChoice.ItemsSource = reply.GetProperty("tiles").EnumerateArray().Select(t => t.ToString()).ToArray();
            tileChoice.SelectedIndex = preset;
            boardGeneration = reply.GetProperty("generation").GetUInt64();
            ApplyWindowState(reply.GetProperty("status"));
            FilterWindows();
            loadingBoard = false;
            await PreviewLayoutAsync();
        }
        catch (PreviewException)
        {
            boardStatus.Text = "The board could not be updated. Try refreshing.";
            throw;
        }
        finally
        {
            boardBusy = loadingBoard = false;
            if (boardGeneration == null) FilterWindows();
            UpdateBoard();
        }
    }

    private async Task PreviewLayoutAsync()
    {
        if (loadingBoard || boardGeneration == null) return;
        int request = ++layoutVersion;
        target = null;
        DrawLayout();
        UpdateBoard();
        int display = displayChoice.SelectedIndex, tile = tileChoice.SelectedIndex;
        if (display < 0 || tile < 0 || !double.IsInteger(inset.Value) || inset.Value is < 0 or > 32)
        {
            layoutInfo.Text = "Select a layout and a whole-pixel inset from 0 to 32.";
            return;
        }
        layoutInfo.Text = "Calculating position…";
        var reply = await CallAsync(new { op = "layout", generation = boardGeneration, display, tile, inset = (int)inset.Value });
        if (request != layoutVersion) return;
        target = Coordinates(reply);
        layoutInfo.Text = Position(target);
        DrawLayout();
        UpdateBoard();
    }

    private void DrawLayout()
    {
        layoutCanvas.Children.Clear();
        if (displays.Length == 0 || layoutCanvas.ActualWidth < 20 || target == null) return;
        double left = displays.Min(d => d.Work[0]), top = displays.Min(d => d.Work[1]);
        double width = displays.Max(d => d.Work[0] + (double)d.Work[2]) - left;
        double height = displays.Max(d => d.Work[1] + (double)d.Work[3]) - top;
        double scale = Math.Min((layoutCanvas.ActualWidth - 12) / width, (layoutCanvas.Height - 12) / height);
        void Draw(int[] r, bool active, int? number = null)
        {
            var box = new Border
            {
                Width = Math.Max(1, r[2] * scale), Height = Math.Max(1, r[3] * scale),
                CornerRadius = new CornerRadius(5), BorderThickness = new Thickness(active ? 2 : 1),
                BorderBrush = Accent, Background = active ? Tint : new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
                Child = number == null ? null : new TextBlock
                {
                    Text = number.ToString(), VerticalAlignment = VerticalAlignment.Center,
                    HorizontalAlignment = HorizontalAlignment.Center
                }
            };
            if (number is int index) box.Tapped += (_, _) => displayChoice.SelectedIndex = index - 1;
            else box.IsHitTestVisible = false;
            Canvas.SetLeft(box, (layoutCanvas.ActualWidth - width * scale) / 2 + (r[0] - left) * scale);
            Canvas.SetTop(box, (layoutCanvas.Height - height * scale) / 2 + (r[1] - top) * scale);
            layoutCanvas.Children.Add(box);
        }
        for (int i = 0; i < displays.Length; i++) Draw(displays[i].Work, false, i + 1);
        Draw(target, true);
    }

    private async Task WindowActionAsync(string op)
    {
        if (boardBusy) return;
        var window = selected;
        var position = target;
        if (op is "pin" or "place" or "release" && window == null) return;
        if (op == "place" && position == null) return;
        boardBusy = true;
        UpdateBoard();
        try
        {
            if (op == "place" && position != null && !await ConfirmAsync("Place this window?",
                $"{window?.Title}\n{displayChoice.SelectedItem}  ·  {tileChoice.SelectedItem}\n{Position(position)}\n\nThis replaces the previous move in Undo.", "Place")) return;
            if (op == "pin" && !await ConfirmAsync("Keep this window on top?",
                $"{window?.Title}\n\nRelease the pin here or close the toolbox normally.", "Pin")) return;
            if (op == "undo" && !await ConfirmAsync("Restore the previous position?", undoTitle, "Undo move")) return;
            ApplyWindowState(await CallAsync(new
            {
                op, confirmed = true, generation = boardGeneration, window = window?.Index, title = undoTitle,
                display = displayChoice.SelectedIndex, tile = tileChoice.SelectedIndex, inset = (int)inset.Value, target = position
            }));
            FilterWindows();
            Notify(op switch
            {
                "place" => "Placement requested. Refresh to check the result.",
                "undo" => "Restore requested. Refresh to check the result.",
                "pin" => "Temporary pin requested.",
                _ => "Pin release requested."
            }, InfoBarSeverity.Success);
        }
        finally
        {
            boardBusy = false;
            UpdateBoard();
        }
    }
}
