using System.Runtime.InteropServices;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private Func<Task>? refreshZones;
    private static void DrawTiles(Canvas canvas, IReadOnlyList<int[]> targets, int active, Action<int, double, double>? choose = null)
    {
        canvas.Children.Clear();
        if (targets.Count == 0 || canvas.ActualWidth < 40) return;
        double minX = targets.Min(r => r[0]), minY = targets.Min(r => r[1]);
        double spanX = targets.Max(r => (double)r[0] + r[2]) - minX;
        double spanY = targets.Max(r => (double)r[1] + r[3]) - minY;
        double scale = Math.Min((canvas.ActualWidth - 12) / spanX, (canvas.Height - 12) / spanY);
        for (int i = 0; i < targets.Count; i++)
        {
            int[] r = targets[i];
            var border = new Border
            {
                Width = Math.Max(1, r[2] * scale), Height = Math.Max(1, r[3] * scale),
                CornerRadius = new CornerRadius(6), BorderBrush = Accent, BorderThickness = new Thickness(active == i ? 3 : 1),
                Background = active == i ? Tint : new SolidColorBrush(Microsoft.UI.Colors.Transparent),
                Child = new TextBlock { Text = (i + 1).ToString(), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center }
            };
            Canvas.SetLeft(border, (canvas.ActualWidth - spanX * scale) / 2 + (r[0] - minX) * scale);
            Canvas.SetTop(border, (canvas.Height - spanY * scale) / 2 + (r[1] - minY) * scale);
            if (choose != null)
            {
                int index = i;
                border.Tapped += (_, e) =>
                {
                    var p = e.GetPosition(border);
                    choose(index, p.X / border.Width, p.Y / border.Height);
                    e.Handled = true;
                };
            }
            canvas.Children.Add(border);
        }
    }

    private Task<JsonElement> DesktopSnapshot(string tool) =>
        CallAsync(new { op = "desk.refresh", tool, host = Environment.ProcessId, requested = true });

    private FrameworkElement DisplayMap(string key)
    {
        bool jump = key == "jump";
        var map = new Canvas { Height = 210 };
        var display = Choice("Display");
        var x = NumberField("X offset (px)", 0, 0, 65535);
        var y = NumberField("Y offset (px)", 0, 0, 65535);
        var status = Body("Refresh to read display geometry. No windows or screen pixels are collected.");
        var detail = Body("");
        var point = Body("");
        ulong? generation = null;
        int[]? before = null;
        int[][] full = [], work = [];
        var summary = "";
        void Target()
        {
            int index = display.SelectedIndex;
            if (index < 0 || index >= work.Length || !double.IsInteger(x.Value) || !double.IsInteger(y.Value)) return;
            point.Text = $"Target desktop coordinates: x {work[index][0] + x.Value}, y {work[index][1] + y.Value}";
        }
        void Draw() => DrawTiles(map, full, display.SelectedIndex, (i, fx, fy) =>
        {
            display.SelectedIndex = i;
            if (!jump) return;
            x.Value = Math.Clamp(Math.Floor(full[i][0] + fx * full[i][2] - work[i][0]), 0, work[i][2] - 1);
            y.Value = Math.Clamp(Math.Floor(full[i][1] + fy * full[i][3] - work[i][1]), 0, work[i][3] - 1);
        });
        void Select()
        {
            int i = display.SelectedIndex;
            if (i < 0 || i >= full.Length) return;
            Draw();
            detail.Text = $"Full display: {Position(full[i])}\nWork area: {Position(work[i])}";
            x.Maximum = work[i][2] - 1;
            y.Maximum = work[i][3] - 1;
            x.Value = work[i][2] / 2;
            y.Value = work[i][3] / 2;
            Target();
        }
        display.SelectionChanged += (_, _) => Select();
        map.SizeChanged += (_, _) => Draw();
        x.ValueChanged += (_, _) => Target();
        y.ValueChanged += (_, _) => Target();
        var refresh = ActionButton("Refresh map", async () =>
        {
            var data = await DesktopSnapshot(key);
            generation = data.GetProperty("generation").GetUInt64();
            var displays = data.GetProperty("displays").EnumerateArray().ToArray();
            full = displays.Select(item => Coordinates(item.GetProperty("screen"))).ToArray();
            work = displays.Select(item => Coordinates(item.GetProperty("work"))).ToArray();
            display.ItemsSource = displays.Select(item => item.GetProperty("label").ToString()).ToArray();
            display.SelectedIndex = 0;
            summary = string.Join("\r\n", displays.Select((item, i) => $"{item.GetProperty("label")}   ·   {Position(full[i])}   ·   Work {Position(work[i])}"));
            status.Text = $"{full.Length} displays   ·   Dimensions in physical pixels";
            Select();
        }, true);
        var back = new Button { Content = "Return to previous position…", IsEnabled = false };
        back.Click += async (_, _) => await GuardAsync(async () =>
        {
            if (before == null || !await ConfirmAsync("Move pointer back?", $"Return to x {before[0]}, y {before[1]}. No click is sent.", "Move back")) return;
            await CallAsync(new { op = "desk.return", before, confirmed = true });
            before = null;
            back.IsEnabled = false;
        });
        var go = ActionButton("Move pointer…", async () =>
        {
            if (generation == null) throw new InvalidOperationException("Refresh the display map first.");
            int[] offset = [Number(x), Number(y)];
            if (!await ConfirmAsync("Move your pointer?", $"{Picked(display)}\n{point.Text}\nNo click is sent.", "Move")) return;
            before = Coordinates(await CallAsync(new { op = "desk.jump", generation, display = display.SelectedIndex, point = offset, confirmed = true }));
            back.IsEnabled = true;
        });
        var targetPanel = Card(Stack(Body("Choose a point on the map or enter offsets within its work area."), Columns(x, y), point,
            Bar(LocalButton("Center", Select), go, back)));
        targetPanel.Visibility = ShowIf(jump);
        return Scroll(Bar(refresh, ActionButton("Copy map", () => CopyAsync(summary))), status,
            Card(Stack(map, display, detail)), targetPanel);
    }

    private FrameworkElement ZoneEditor()
    {
        var columns = LineField("Column weights", "1:1", 32);
        var rows = LineField("Row weights", "1", 32);
        var margin = NumberField("Inset (px)", 8, 0, 32);
        var display = Choice("Display");
        var map = new Canvas { Height = 155 };
        var splitZone = Choice("Zone to split");
        var splitDirection = Choice("Divide into", "Left and right", "Top and bottom");
        var portion = NumberField("First part (%)", 50, 1, 99);
        var splits = new List<ZoneCut>();
        var assignments = Stack();
        var info = Body("Enter weights such as 1:2:1 to split an axis. Refresh to select windows and a display.");
        var title = LineField("Layout name", limit: 48);
        var library = Stack();
        int[][] targets = [];
        string[] windows = [];
        ulong? generation = null;
        int version = 0;
        var choices = new List<ComboBox>();
        void Invalidate()
        {
            ++version;
            targets = [];
            choices.Clear();
            splitZone.ItemsSource = null;
            map.Children.Clear();
            assignments.Children.Clear();
        }
        void ShowGrids(JsonElement grids)
        {
            library.Children.Clear();
            foreach (var item in grids.EnumerateObject())
            {
                string name = item.Name;
                string x = string.Join(":", Coordinates(item.Value.GetProperty("columns")));
                string y = string.Join(":", Coordinates(item.Value.GetProperty("rows")));
                int gap = item.Value.GetProperty("inset").GetInt32();
                var cuts = item.Value.GetProperty("splits").EnumerateArray().Select(part => new ZoneCut(
                    part.GetProperty("zone").GetInt32(), part.GetProperty("vertical").GetBoolean(),
                    part.GetProperty("percent").GetInt32())).ToArray();
                var use = LocalButton("Use", () =>
                {
                    columns.Text = x;
                    rows.Text = y;
                    margin.Value = gap;
                    splits = [.. cuts];
                    Invalidate();
                    info.Text = $"Loaded {name} with {cuts.Length} splits. Preview to assign windows.";
                });
                var remove = ActionButton("Delete…", async () =>
                {
                    if (await ConfirmAsync("Delete this grid?", name, "Delete"))
                        ShowGrids(await CallAsync(new { op = "desk.removeGrid", name, confirmed = true }));
                });
                library.Children.Add(Row(Label(name), Body($"{x} × {y}   ·   {cuts.Length} splits   ·   {gap} px"), Bar(use, remove)));
            }
            if (library.Children.Count == 0) library.Children.Add(Body("No saved grids."));
        }
        void Draw() => DrawTiles(map, targets, splitZone.SelectedIndex, (i, _, _) => splitZone.SelectedIndex = i);
        async Task Preview(List<ZoneCut> candidate)
        {
            if (generation == null) throw new InvalidOperationException("Refresh the window list first.");
            int request = ++version;
            var result = await CallAsync(new
            {
                op = "desk.layout", generation, display = display.SelectedIndex, columns = columns.Text, rows = rows.Text,
                inset = Number(margin), splits = candidate
            });
            if (request != version) return;
            int[] previous = choices.Select(box => box.SelectedIndex).ToArray();
            Invalidate();
            splits = candidate;
            targets = result.EnumerateArray().Select(Coordinates).ToArray();
            splitZone.ItemsSource = Enumerable.Range(1, targets.Length).Select(i => $"Zone {i}").ToArray();
            splitZone.SelectedIndex = 0;
            for (int i = 0; i < targets.Length; i++)
            {
                var choose = Choice($"Zone {i + 1}   ·   {Position(targets[i])}", windows.Prepend("Leave empty").ToArray());
                if (i < previous.Length) choose.SelectedIndex = previous[i];
                choices.Add(choose);
                assignments.Children.Add(choose);
            }
            Draw();
            info.Text = $"{targets.Length} zones. Assign each window only once, then review the placement.";
        }
        var cut = ActionButton("Split selected zone", async () =>
        {
            if (splitZone.SelectedIndex < 0) throw new InvalidOperationException("Preview the grid first.");
            await Preview([.. splits, new(splitZone.SelectedIndex, splitDirection.SelectedIndex == 0, Number(portion))]);
        });
        var undoCut = ActionButton("Undo split", async () =>
        {
            if (splits.Count == 0) throw new InvalidOperationException("No split to undo.");
            await Preview(splits.Take(splits.Count - 1).ToList());
        });
        splitZone.SelectionChanged += (_, _) => Draw();
        columns.TextChanging += (_, _) => { splits.Clear(); Invalidate(); };
        rows.TextChanging += (_, _) => { splits.Clear(); Invalidate(); };
        margin.ValueChanged += (_, _) => Invalidate();
        display.SelectionChanged += (_, _) => Invalidate();
        map.SizeChanged += (_, _) => Draw();
        async Task Refresh()
        {
            if (!await ConfirmAsync("Read window titles?", "List normal, visible desktop windows and display work areas once.", "List")) return;
            var state = await DesktopSnapshot("zones");
            Invalidate();
            windows = state.GetProperty("windows").EnumerateArray().Select(w => w.GetProperty("title").ToString()).ToArray();
            generation = state.GetProperty("generation").GetUInt64();
            display.ItemsSource = state.GetProperty("displays").EnumerateArray().Select(d => d.GetProperty("label").ToString()).ToArray();
            display.SelectedIndex = 0;
            info.Text = $"{windows.Length} normal windows available. Build a preview to assign them.";
        }
        refreshZones = Refresh;
        var refresh = ActionButton("List windows  F5", Refresh);
        var arrange = ActionButton("Review placement…", async () =>
        {
            int?[] selected = choices.Select(box => box.SelectedIndex > 0 ? (int?)(box.SelectedIndex - 1) : null).ToArray();
            var lines = selected.Select((id, i) => id is int index ? $"{windows[index]} → {Position(targets[i])}" : null)
                .Where(row => row != null).ToArray();
            if (lines.Length == 0) throw new InvalidOperationException("Assign at least one window in the preview.");
            var report = Editor("Updates", "", true);
            report.Text = string.Join("\r\n", lines);
            if (!await ReviewDialogAsync("Place the assigned windows?", Stack(Body("Undo layout will keep the previous positions for this operation."), report), "Place")) return;
            await WhileBusyAsync(async () =>
            {
                await CallAsync(new
                {
                    op = "desk.arrange", generation, display = display.SelectedIndex, choices = selected, targets, columns = columns.Text,
                    rows = rows.Text, inset = Number(margin), splits, confirmed = true
                });
                Invalidate();
                info.Text = "Placement requested. Refresh to verify the new positions.";
            });
        });
        var restore = ActionButton("Undo layout…", async () =>
        {
            if (!await ConfirmAsync("Undo last layout?", "Restore positions of windows moved by the last group placement.", "Undo")) return;
            await CallAsync(new { op = "desk.undo", confirmed = true });
            info.Text = "Restore requested. Refresh the window list.";
            Invalidate();
        });
        var clear = ActionButton("Clear titles", async () =>
        {
            await CallAsync(new { op = "desk.clear", tool = "zones" });
            generation = null;
            Invalidate();
            windows = [];
            info.Text = "Refresh to list windows.";
        });
        var save = ActionButton("Save grid", async () => ShowGrids(await CallAsync(new
        {
            op = "desk.saveGrid", name = title.Text, columns = columns.Text, rows = rows.Text, inset = Number(margin), splits, confirmed = true
        })));
        return Scroll(Card(Stack(Columns(columns, rows, margin), display, Bar(refresh, clear, ActionButton("Preview grid", () => Preview(splits), true)))),
            info, Card(Stack(map, Columns(splitZone, splitDirection, portion), Bar(cut, undoCut),
                Caption("Up to 12 zones. Editing the column or row weights resets all splits."), assignments, Bar(arrange, restore))),
            Card(Stack(title, Bar(save, ActionButton("Load grids", async () => ShowGrids(await CallAsync(new { op = "desk.grids" })))), library)));
    }

    private sealed record ZoneCut(int zone, bool vertical, int percent);

    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern uint GetWindowThreadProcessId(nint hwnd, out uint pid);

    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool SetForegroundWindow(nint hwnd);

    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool ShowWindowAsync(nint hwnd, int command);

    private async Task<nint> CheckedWindowAsync(string tool, ulong generation, int index)
    {
        var result = await CallAsync(new { op = "desk.source", tool, generation, window = index, confirmed = true });
        var hwnd = (nint)result.GetProperty("hwnd").GetInt64();
        if (GetWindowThreadProcessId(hwnd, out uint pid) == 0 || pid != result.GetProperty("pid").GetUInt32())
            throw new InvalidOperationException("The window was replaced. Refresh and try again.");
        return hwnd;
    }

    private FrameworkElement QuickLaunch()
    {
        var query = SearchBox("Find a utility, saved app or listed window   ·   Ctrl+F");
        toolSearches["orbit"] = query;
        var results = Stack();
        var info = Body("No apps or windows discovered automatically. Launches require confirmation and never pass arguments.");
        var name = LineField("Bookmark name", limit: 48);
        JsonElement[] windows = [], apps = [];
        ulong generation = 0;
        void Filter()
        {
            string term = query.Text.Trim();
            results.Children.Clear();
            bool Match(string text) => text.Contains(term, StringComparison.CurrentCultureIgnoreCase);
            foreach (var item in apps)
            {
                string title = item.GetProperty("name").ToString();
                string path = item.GetProperty("path").ToString();
                if (!Match(title + " " + path)) continue;
                var launch = ActionButton("Launch…", async () =>
                {
                    if (!await ConfirmAsync("Start this executable?", $"{title}\n{path}\n\nOnly start programs you trust. No arguments will be passed.", "Launch")) return;
                    await CallAsync(new { op = "desk.launch", name = title, path, requested = true, confirmed = true });
                    Notify("Launch requested.", InfoBarSeverity.Success);
                });
                var forget = ActionButton("Remove", async () =>
                {
                    if (await ConfirmAsync("Forget this bookmark?", $"{title}\n{path}\nThe program itself is untouched.", "Forget"))
                        UpdateApps(await CallAsync(new { op = "desk.removeApp", name = title, requested = true, confirmed = true }));
                });
                results.Children.Add(Card(Stack(Heading(title), Body(path), Bar(launch, forget))));
            }
            foreach (var (item, index) in windows.Select((item, i) => (item, i)))
            {
                string title = item.GetProperty("title").ToString();
                if (!Match(title)) continue;
                var activate = ActionButton("Switch…", async () =>
                {
                    if (!await ConfirmAsync("Switch to this window?", title, "Switch")) return;
                    var hwnd = await CheckedWindowAsync("orbit", generation, index);
                    if (item.GetProperty("state").ToString() == "Minimized") ShowWindowAsync(hwnd, 9);
                    if (!SetForegroundWindow(hwnd)) Notify("Windows prevented the focus change. Select the window on the taskbar.");
                });
                results.Children.Add(Card(Row(new FontIcon { Glyph = "\uE8A9" }, Body(title), activate)));
            }
            foreach (var tool in Tools.Where(t => t.Key != "orbit" && Match(t.Name + " " + t.Keywords)))
                results.Children.Add(Row(new FontIcon { Glyph = tool.Glyph, Foreground = Accent }, Label(tool.Name), LocalButton("Open", () => GoTo(ToolPage(tool.Key)))));
            if (results.Children.Count == 0) results.Children.Add(Body("No matching entries."));
        }
        void UpdateApps(JsonElement data)
        {
            apps = data.EnumerateArray().ToArray();
            Filter();
        }
        query.TextChanged += (_, _) => Filter();
        var list = ActionButton("List windows", async () =>
        {
            if (!await ConfirmAsync("Read open window titles?", "List visible windows once for switching. Nothing is stored.", "List")) return;
            var results = await DesktopSnapshot("orbit");
            windows = results.GetProperty("windows").EnumerateArray().ToArray();
            generation = results.GetProperty("generation").GetUInt64();
            Filter();
        });
        var clear = ActionButton("Clear list", async () =>
        {
            await CallAsync(new { op = "desk.clear", tool = "orbit" });
            windows = apps = [];
            Filter();
        });
        var save = ActionButton("Save bookmark…", async () =>
        {
            var paths = Selection("orbit").Paths;
            if (!await ConfirmAsync("Save this local app?", $"{name.Text}\n{paths[0]}\n\nThe local bookmark is protected for this Windows account. Nothing will launch.", "Save")) return;
            UpdateApps(await CallAsync(new { op = "desk.register", paths, name = name.Text, requested = true, confirmed = true }));
        });
        Filter();
        var add = new Expander
        {
            Header = "Add a local program", HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch,
            Content = Stack(InputPicker("orbit", "Select one trusted local .exe."), name, save)
        };
        return Scroll(query, info, Bar(ActionButton("Load bookmarks", async () => UpdateApps(await CallAsync(new { op = "desk.apps", requested = true }))), list, clear),
            add, results);
    }
}
