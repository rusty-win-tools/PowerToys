using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.RegularExpressions;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;
using Windows.Graphics;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record LiveTile(string Kind, int[]? Region = null, string Text = "", int Seconds = 0, bool Utc = false,
        int Index = -1, ulong Generation = 0, string Title = "")
    {
        public string Label { get; init; } = "";
        public int[]? Place { get; init; }
        public int Size { get; init; } = 18;
        public string Tone { get; init; } = "Normal";
        public bool Twelve { get; init; }
        public bool ShowSeconds { get; init; } = true;
        public bool ShowDate { get; init; } = true;
        public string Metric { get; init; } = "Both";
        public bool Capacity { get; init; } = true;
        public string Description => (Label.Length > 0 ? $"{Label}   ·   " : "") + (Kind switch
        {
            "Crop" when Region is { } r => (Title == "" ? "Select a source and choose Bind" : Title)
                + $"   ·   {r[2]} × {r[3]}% at {r[0]}, {r[1]}%",
            "Clock" => Utc ? "UTC clock" : "Local clock",
            "Countdown" => $"Countdown · {Interval(Seconds)}",
            "Note" => $"Note · {Text}",
            _ => Metric switch { "Cpu" => "CPU", "Memory" => "Physical memory", _ => "CPU and physical memory" }
        });

        private object Contents() => Kind switch
        {
            "Crop" => new { kind = Kind, region = Region },
            "Clock" => new { kind = Kind, utc = Utc, twelve = Twelve, seconds = ShowSeconds, date = ShowDate },
            "Countdown" => new { kind = Kind, seconds = Seconds },
            "Note" => new { kind = Kind, text = Text, size = Size, tone = Tone },
            _ => new { kind = "Load", metric = Metric, capacity = Capacity }
        };

        public object Save() => new { label = Label, place = Place, content = Contents() };

        public static LiveTile Load(JsonElement item)
        {
            var tile = item.GetProperty("content");
            LiveTile loaded = tile.GetProperty("kind").ToString() switch
            {
                "Crop" => new("Crop", Coordinates(tile.GetProperty("region"))),
                "Clock" => new("Clock", Utc: tile.GetProperty("utc").GetBoolean())
                {
                    Twelve = tile.GetProperty("twelve").GetBoolean(), ShowDate = tile.GetProperty("date").GetBoolean(),
                    ShowSeconds = tile.GetProperty("seconds").GetBoolean()
                },
                "Countdown" => new("Countdown", Seconds: tile.GetProperty("seconds").GetInt32()),
                "Note" => new("Note", Text: tile.GetProperty("text").ToString())
                {
                    Size = tile.GetProperty("size").GetInt32(), Tone = tile.GetProperty("tone").ToString()
                },
                "Load" => new("Load") { Metric = tile.GetProperty("metric").ToString(), Capacity = tile.GetProperty("capacity").GetBoolean() },
                _ => throw new InvalidOperationException("Unknown saved tile.")
            };
            var place = item.GetProperty("place");
            return loaded with { Label = item.GetProperty("label").ToString(), Place = place.ValueKind == JsonValueKind.Array ? Coordinates(place) : null };
        }

        public int[] Position(int index, int count, int columns)
        {
            if (Place != null) return Place;
            columns = Math.Min(count, columns);
            int rows = (count + columns - 1) / columns, col = index % columns, row = index / columns;
            int x = col * 100 / columns, y = row * 100 / rows;
            return [x, y, (col + 1) * 100 / columns - x, (row + 1) * 100 / rows - y];
        }
    }

    private sealed class CropOverlay
    {
        [StructLayout(LayoutKind.Sequential)]
        private struct Rect
        {
            public int Left, Top, Right, Bottom;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct Thumbnail
        {
            public uint Flags;
            public Rect Destination, Source;
            public byte Opacity;
            public int Visible, ClientOnly;
        }

        [DllImport("dwmapi.dll", ExactSpelling = true)]
        private static extern int DwmRegisterThumbnail(nint destination, nint source, out nint thumbnail);

        [DllImport("dwmapi.dll", ExactSpelling = true)]
        private static extern int DwmUpdateThumbnailProperties(nint thumbnail, in Thumbnail settings);

        [DllImport("dwmapi.dll", ExactSpelling = true)]
        private static extern int DwmQueryThumbnailSourceSize(nint thumbnail, out SizeInt32 size);

        [DllImport("dwmapi.dll", ExactSpelling = true)]
        private static extern int DwmUnregisterThumbnail(nint thumbnail);

        private readonly Window window;
        private readonly Grid grid;
        private readonly List<(Border Cell, nint Thumbnail, int[] Region)> views = [];
        private readonly List<Action> repaint = [];
        private readonly List<(TextBlock Value, LiveTile Tile)> monitors = [];
        private readonly DispatcherTimer timer = new() { Interval = TimeSpan.FromSeconds(1) };
        private JsonElement? sample;
        private bool reading;
        internal bool Active { get; private set; } = true;

        internal CropOverlay(MainWindow owner, IReadOnlyList<(LiveTile Tile, nint Source)> tiles, int columns, bool pin)
        {
            var surface = new Canvas();
            var pause = new Button { Content = "Pause feeds" };
            var curtain = new Button { Content = "Hide board  Ctrl+H" };
            var cells = new List<(Border Cell, int[] Place)>();
            bool hidden = false, paused = false;
            grid = Below(Bar(curtain, pause, LocalButton("Stop", Stop)), surface);
            grid.Margin = new Thickness(10);
            window = new Window { Title = "Rusty PowerToys  ·  Live board", Content = grid };
            var hwnd = WinRT.Interop.WindowNative.GetWindowHandle(window);
            window.Closed += (_, _) => Release();
            try
            {
                columns = Math.Min(tiles.Count, columns);
                int rows = (tiles.Count + columns - 1) / columns;
                for (int i = 0; i < tiles.Count; i++)
                {
                    var (tile, source) = tiles[i];
                    var cell = new Border { Background = Tint, CornerRadius = new CornerRadius(8), Padding = new Thickness(6) };
                    var body = new Border();
                    cell.Child = tile.Label.Length == 0 ? body : Below(Label(tile.Label), body);
                    cells.Add((cell, tile.Position(i, tiles.Count, columns)));
                    surface.Children.Add(cell);
                    if (source != 0 && tile.Region is { } region)
                    {
                        Marshal.ThrowExceptionForHR(DwmRegisterThumbnail(hwnd, source, out var thumbnail));
                        views.Add((body, thumbnail, region));
                    }
                    else body.Child = Widget(tile);
                }
                if (window.AppWindow.Presenter is OverlappedPresenter presenter) presenter.IsAlwaysOnTop = pin;
                window.AppWindow.Resize(new SizeInt32(Math.Clamp(columns * 360, 500, 1100), Math.Clamp(rows * 240, 320, 760)));
                void Layout()
                {
                    if (!Active || grid.XamlRoot == null) return;
                    try
                    {
                        foreach (var (cell, thumbnail, region) in views)
                        {
                            if (hidden || paused)
                            {
                                var conceal = new Thumbnail { Flags = 8, Visible = 0 };
                                Marshal.ThrowExceptionForHR(DwmUpdateThumbnailProperties(thumbnail, in conceal));
                            }
                            else Update(cell, thumbnail, region);
                        }
                    }
                    catch (Exception e) when (e is COMException or InvalidOperationException or ArgumentException or UnauthorizedAccessException)
                    {
                        owner.Notify("Live board closed: the source is no longer available.", InfoBarSeverity.Warning);
                        Stop();
                    }
                }
                surface.SizeChanged += (_, _) =>
                {
                    foreach (var (cell, place) in cells)
                    {
                        Canvas.SetLeft(cell, surface.ActualWidth * place[0] / 100 + 3);
                        Canvas.SetTop(cell, surface.ActualHeight * place[1] / 100 + 3);
                        cell.Width = Math.Max(0, surface.ActualWidth * place[2] / 100 - 6);
                        cell.Height = Math.Max(0, surface.ActualHeight * place[3] / 100 - 6);
                    }
                    surface.DispatcherQueue.TryEnqueue(Layout);
                };
                pause.Visibility = ShowIf(views.Count != 0);
                pause.Click += (_, _) =>
                {
                    paused = !paused;
                    pause.Content = paused ? "Resume feeds" : "Pause feeds";
                    Layout();
                };
                void Privacy()
                {
                    hidden = !hidden;
                    sample = null;
                    curtain.Content = hidden ? "Show board  Ctrl+H" : "Hide board  Ctrl+H";
                    surface.Opacity = hidden ? 0 : 1;
                    surface.IsHitTestVisible = pause.IsEnabled = !hidden;
                    Layout();
                }
                curtain.Click += (_, _) => Privacy();
                var privacyKey = new KeyboardAccelerator { Key = VirtualKey.H, Modifiers = VirtualKeyModifiers.Control };
                privacyKey.Invoked += (_, args) => { args.Handled = true; Privacy(); };
                grid.KeyboardAccelerators.Add(privacyKey);
                grid.Loaded += (_, _) => Layout();
                timer.Tick += async (_, _) =>
                {
                    if (!Active || hidden) return;
                    if (!paused) Layout();
                    foreach (var update in repaint) update();
                    if (reading || monitors.Count == 0 || !Active || owner.hostClosing || owner.hostCheckingClose) return;
                    reading = true;
                    try
                    {
                        var data = await owner.CallAsync(new { op = "desk.sampleLoad", before = sample, requested = true, confirmed = true });
                        if (!Active || hidden) return;
                        sample = data.GetProperty("sample");
                        var cpu = data.GetProperty("cpu");
                        string text = cpu.ValueKind == JsonValueKind.Number ? $"{cpu.GetDouble():F0}%" : "Sampling…";
                        ulong total = data.GetProperty("total").GetUInt64(), free = data.GetProperty("free").GetUInt64();
                        foreach (var (monitor, tile) in monitors)
                        {
                            var lines = new List<string>();
                            if (tile.Metric != "Memory") lines.Add($"CPU   {text}");
                            if (tile.Metric != "Cpu")
                            {
                                lines.Add($"RAM   {data.GetProperty("memory")}%");
                                if (tile.Capacity) lines.Add($"{(total - free) / 1073741824d:F1} / {total / 1073741824d:F1} GiB");
                            }
                            monitor.Text = string.Join("\n", lines);
                        }
                    }
                    catch (PreviewException)
                    {
                        foreach (var (monitor, _) in monitors) monitor.Text = "System counters unavailable.";
                        monitors.Clear();
                    }
                    catch (OperationCanceledException) when (owner.hostClosing) { }
                    finally { reading = false; }
                };
                window.Activate();
                if (Active && (repaint.Count > 0 || monitors.Count > 0 || views.Count > 0)) timer.Start();
            }
            catch
            {
                Release();
                window.Close();
                throw;
            }
        }

        private FrameworkElement Widget(LiveTile tile)
        {
            if (tile.Kind == "Note")
            {
                var lines = new StackPanel { Spacing = 3 };
                foreach (var line in tile.Text.ReplaceLineEndings("\n").Split('\n'))
                {
                    var note = Body("");
                    note.FontSize = tile.Size;
                    note.IsTextSelectionEnabled = true;
                    if (tile.Tone == "Accent") note.Foreground = Accent;
                    if (tile.Tone is "Green" or "Orange") note.Foreground =
                        new SolidColorBrush(tile.Tone == "Green" ? Microsoft.UI.Colors.SeaGreen : Microsoft.UI.Colors.DarkOrange);
                    string text = line;
                    if (line.StartsWith("# ", StringComparison.Ordinal))
                    {
                        text = line[2..];
                        note.FontSize *= 1.3;
                        note.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
                    }
                    if (text.StartsWith("- ", StringComparison.Ordinal)) text = "•  " + text[2..];
                    int offset = 0;
                    foreach (Match token in Regex.Matches(text, @"\*\*(.+?)\*\*|_([^_]+)_|`([^`]+)`"))
                    {
                        note.Inlines.Add(new Run { Text = text[offset..token.Index] });
                        note.Inlines.Add(token.Value[0] switch
                        {
                            '*' => new Run { Text = token.Groups[1].Value, FontWeight = Microsoft.UI.Text.FontWeights.Bold },
                            '_' => new Run { Text = token.Groups[2].Value, FontStyle = Windows.UI.Text.FontStyle.Italic },
                            _ => new Run { Text = token.Groups[3].Value, FontFamily = new FontFamily("Consolas") }
                        });
                        offset = token.Index + token.Length;
                    }
                    note.Inlines.Add(new Run { Text = text[offset..] });
                    lines.Children.Add(note);
                }
                return Scroll(lines);
            }
            var value = new TextBlock { FontSize = 22, HorizontalAlignment = HorizontalAlignment.Center, TextAlignment = TextAlignment.Center };
            var result = Stack(value);
            result.VerticalAlignment = VerticalAlignment.Center;
            if (tile.Kind == "Load")
            {
                value.Text = "Sampling…";
                monitors.Add((value, tile));
            }
            else if (tile.Kind == "Clock")
            {
                void Tick()
                {
                    var now = tile.Utc ? DateTime.UtcNow : DateTime.Now;
                    string format = (tile.Twelve ? "hh:mm" : "HH:mm") + (tile.ShowSeconds ? ":ss" : "") + (tile.Twelve ? " tt" : "");
                    value.Text = now.ToString(format) + (tile.Utc ? " UTC" : "") + (tile.ShowDate ? $"\n{now:ddd, d MMM}" : "");
                }
                Tick();
                repaint.Add(Tick);
            }
            else
            {
                var watch = new Stopwatch();
                var toggle = new Button { Content = "Start" };
                void Tick()
                {
                    long remaining = Math.Max(0, tile.Seconds - (long)watch.Elapsed.TotalSeconds);
                    value.Text = Interval(remaining);
                    if (remaining == 0) { watch.Stop(); toggle.Content = "Again"; value.Text = "Time’s up"; return; }
                    toggle.Content = watch.IsRunning ? "Pause" : watch.ElapsedTicks == 0 ? "Start" : "Resume";
                }
                toggle.Click += (_, _) =>
                {
                    if (watch.Elapsed.TotalSeconds >= tile.Seconds) watch.Restart();
                    else if (watch.IsRunning) watch.Stop();
                    else watch.Start();
                    Tick();
                };
                var reset = LocalButton("Reset", () => { watch.Reset(); Tick(); });
                var controls = Bar(toggle, reset);
                controls.HorizontalAlignment = HorizontalAlignment.Center;
                result.Children.Add(controls);
                Tick();
                repaint.Add(Tick);
            }
            return result;
        }

        private void Update(Border cell, nint thumbnail, int[] region)
        {
            if (cell.ActualWidth < 1 || cell.ActualHeight < 1) return;
            var point = cell.TransformToVisual(grid).TransformPoint(new Point(0, 0));
            double dpi = grid.XamlRoot.RasterizationScale;
            int left = (int)((point.X + grid.Margin.Left) * dpi);
            int top = (int)((point.Y + grid.Margin.Top) * dpi);
            int availableWidth = (int)(cell.ActualWidth * dpi), availableHeight = (int)(cell.ActualHeight * dpi);
            Marshal.ThrowExceptionForHR(DwmQueryThumbnailSourceSize(thumbnail, out var size));
            var crop = new Rect
            {
                Left = size.Width * region[0] / 100,
                Top = size.Height * region[1] / 100,
                Right = size.Width * (region[0] + region[2]) / 100,
                Bottom = size.Height * (region[1] + region[3]) / 100
            };
            int w = crop.Right - crop.Left, h = crop.Bottom - crop.Top;
            if (w < 1 || h < 1) throw new InvalidOperationException("This crop is empty.");
            double scale = Math.Min((double)availableWidth / w, (double)availableHeight / h);
            int x = (availableWidth - (int)(w * scale)) / 2, y = (availableHeight - (int)(h * scale)) / 2;
            var options = new Thumbnail
            {
                Flags = 1 | 2 | 4 | 8 | 16, Visible = 1, Opacity = 255, Source = crop,
                Destination = new Rect { Left = left + x, Top = top + y, Right = left + availableWidth - x, Bottom = top + availableHeight - y }
            };
            Marshal.ThrowExceptionForHR(DwmUpdateThumbnailProperties(thumbnail, in options));
        }

        private void Release()
        {
            Active = false;
            timer.Stop();
            foreach (var view in views) DwmUnregisterThumbnail(view.Thumbnail);
            views.Clear();
        }

        internal void Stop()
        {
            if (!Active) return;
            Release();
            window.Close();
        }
    }

    private async Task<LiveTile?> EditLiveTileAsync(LiveTile tile, int[] place)
    {
        static (StackPanel Panel, Func<int[]> Read) Area(int[] rect)
        {
            var left = NumberField("Left (%)", rect[0], 0, 99);
            var top = NumberField("Top (%)", rect[1], 0, 99);
            var width = NumberField("Width (%)", rect[2], 1, 100);
            var height = NumberField("Height (%)", rect[3], 1, 100);
            int[] Read()
            {
                int[] value = [Number(left), Number(top), Number(width), Number(height)];
                if (value[0] + value[2] > 100 || value[1] + value[3] > 100)
                    throw new InvalidOperationException("The selected rectangle must fit inside 100% on each axis.");
                return value;
            }
            return (Stack(Columns(left, top), Columns(width, height)), Read);
        }
        var label = LineField("Tile label (optional)", tile.Label, 80);
        var fields = Stack(label);
        Func<LiveTile> read;
        if (tile.Region is { } region)
        {
            var crop = Area(region);
            fields.Children.Add(Heading("Source crop"));
            fields.Children.Add(crop.Panel);
            read = () => tile with { Region = crop.Read() };
        }
        else if (tile.Kind == "Clock")
        {
            var utc = new CheckBox { Content = "UTC", IsChecked = tile.Utc };
            var twelve = new CheckBox { Content = "12-hour clock", IsChecked = tile.Twelve };
            var seconds = new CheckBox { Content = "Seconds", IsChecked = tile.ShowSeconds };
            var date = new CheckBox { Content = "Date", IsChecked = tile.ShowDate };
            fields.Children.Add(Columns(utc, twelve));
            fields.Children.Add(Columns(seconds, date));
            read = () => tile with
            {
                Utc = utc.IsChecked == true, Twelve = twelve.IsChecked == true,
                ShowSeconds = seconds.IsChecked == true, ShowDate = date.IsChecked == true
            };
        }
        else if (tile.Kind == "Countdown")
        {
            var duration = NumberField("Minutes", tile.Seconds / 60, 0, 1439);
            var seconds = NumberField("Seconds", tile.Seconds % 60, 0, 59);
            fields.Children.Add(Columns(duration, seconds));
            read = () => tile with { Seconds = Number(duration) * 60 + Number(seconds) };
        }
        else if (tile.Kind == "Note")
        {
            var text = Editor("Note", "Write a note.");
            text.Height = 130;
            text.MaxLength = 2048;
            text.Text = tile.Text;
            var size = NumberField("Font size", tile.Size, 12, 40);
            var tone = Choice("Color", "Normal", "Accent", "Green", "Orange");
            tone.SelectedItem = tile.Tone;
            fields.Children.Add(text);
            fields.Children.Add(Caption("# Heading, - list, **bold**, _italic_ or `code`. Links are plain text."));
            fields.Children.Add(Columns(size, tone));
            read = () => tile with { Text = text.Text, Size = Number(size), Tone = Picked(tone) };
        }
        else
        {
            var meter = Choice("Show", "CPU and memory", "CPU only", "Memory only");
            meter.SelectedIndex = tile.Metric switch { "Cpu" => 1, "Memory" => 2, _ => 0 };
            var capacity = new CheckBox { Content = "Show used / total physical memory", IsChecked = tile.Capacity };
            fields.Children.Add(meter);
            fields.Children.Add(capacity);
            read = () => tile with
            {
                Metric = meter.SelectedIndex switch { 1 => "Cpu", 2 => "Memory", _ => "Both" },
                Capacity = capacity.IsChecked == true
            };
        }
        var custom = new CheckBox { Content = "Position manually on the board", IsChecked = tile.Place != null };
        var placement = Area(place);
        placement.Panel.Visibility = ShowIf(custom.IsChecked == true);
        custom.Click += (_, _) => placement.Panel.Visibility = ShowIf(custom.IsChecked == true);
        fields.Children.Add(custom);
        fields.Children.Add(placement.Panel);
        var form = Scroll(fields);
        form.MaxHeight = Math.Max(210, Root.ActualHeight - 235);
        if (!await ReviewDialogAsync("Edit tile", form, "Apply to draft")) return null;
        return read() with { Label = label.Text.Trim(), Place = custom.IsChecked == true ? placement.Read() : null };
    }

    private FrameworkElement LiveCrops()
    {
        var source = Choice("Source window");
        var left = NumberField("Left (%)", 0, 0, 99);
        var top = NumberField("Top (%)", 0, 0, 99);
        var width = NumberField("Width (%)", 100, 1, 100);
        var height = NumberField("Height (%)", 100, 1, 100);
        var pin = new CheckBox { Content = "Keep live board on top" };
        var columns = NumberField("Board columns", 2, 1, 4);
        var note = Editor("Note", "Type a note to include on the board.");
        note.Height = 105;
        note.MaxLength = 2048;
        var minutes = NumberField("Minutes", 5, 0, 1439);
        var seconds = NumberField("Seconds", 0, 0, 59);
        var cards = Stack();
        var layouts = Stack();
        var name = LineField("Layout name", limit: 48);
        var board = new List<LiveTile>();
        var map = new Canvas { Height = 162 };
        var saved = new Dictionary<string, JsonElement>(StringComparer.Ordinal);
        CropOverlay? overlay = null;
        bool dirty = false;
        ulong generation = 0;
        void Stop() => overlay?.Stop();
        cleanup.Add(Stop);
        liveChecks.Add(() => overlay?.Active == true);
        unsavedChecks.Add(() => note.Text.Length > 0 || dirty && board.Count > 0);
        LiveTile Bound(LiveTile tile) => tile with { Index = source.SelectedIndex, Generation = generation, Title = Picked(source) };
        void Draw()
        {
            map.Visibility = ShowIf(board.Count > 0);
            if (!double.IsInteger(columns.Value)) return;
            DrawTiles(map, board.Select((tile, i) => tile.Position(i, board.Count, Number(columns))).ToArray(), -1,
                (i, _, _) => cards.Children[i].StartBringIntoView());
        }
        map.SizeChanged += (_, _) => Draw();
        static void Validate(LiveTile tile)
        {
            if (tile.Kind == "Note" && string.IsNullOrWhiteSpace(tile.Text)) throw new InvalidOperationException("Type a note first.");
            if (tile.Kind == "Countdown" && tile.Seconds < 1) throw new InvalidOperationException("Set a duration of at least one second.");
        }
        void Show()
        {
            cards.Children.Clear();
            if (board.Count == 0) cards.Children.Add(Body("Add a window crop or widget. Each board can hold up to 12 tiles."));
            foreach (var (tile, i) in board.Select((item, index) => (item, index)))
            {
                var commands = Bar(ActionButton("Edit", async () =>
                {
                    var edited = await EditLiveTileAsync(tile, tile.Position(i, board.Count, Number(columns)));
                    if (edited == null) return;
                    Validate(edited);
                    if (i >= board.Count || board[i] != tile) throw new InvalidOperationException("The tile changed. Review it again.");
                    board[i] = edited;
                    dirty = true;
                    Show();
                }));
                if (tile.Region != null)
                {
                    commands.Children.Add(ActionButton("Bind", () =>
                    {
                        board[i] = Bound(tile);
                        Show();
                        return Task.CompletedTask;
                    }));
                    if (tile.Index >= 0) commands.Children.Add(ActionButton("Focus…", async () =>
                    {
                        if (!await ConfirmAsync("Switch to this source?", tile.Title, "Switch")) return;
                        if (!SetForegroundWindow(await CheckedWindowAsync("mosaic", tile.Generation, tile.Index)))
                            Notify("Windows blocked this focus change.");
                    }));
                }
                void Move(int delta)
                {
                    int other = i + delta;
                    if (other < 0 || other >= board.Count) return;
                    (board[i], board[other]) = (board[other], board[i]);
                    dirty = true;
                    Show();
                }
                if (board.Count < 12) commands.Children.Add(ActionButton("Duplicate", () => Add(tile with { Place = null })));
                if (i > 0) commands.Children.Add(LocalButton("Up", () => Move(-1)));
                if (i + 1 < board.Count) commands.Children.Add(LocalButton("Down", () => Move(1)));
                commands.Children.Add(ActionButton("Remove", async () =>
                {
                    if (tile.Kind == "Note" && !await ConfirmAsync("Remove note from this layout?", "The note remains in any previously saved copy.", "Remove")) return;
                    board.RemoveAt(i);
                    dirty = true;
                    Show();
                }));
                cards.Children.Add(Stack(Body($"{i + 1}. {tile.Description}"), commands));
            }
            Draw();
        }
        Task Add(LiveTile item, bool consumeNote = false)
        {
            if (board.Count >= 12) throw new InvalidOperationException("Remove a tile first. Limit: twelve.");
            Validate(item);
            board.Add(item);
            dirty = true;
            if (consumeNote) note.Text = "";
            Show();
            return Task.CompletedTask;
        }
        void Unbind()
        {
            for (int i = 0; i < board.Count; i++)
                if (board[i].Kind == "Crop") board[i] = board[i] with { Title = "", Index = -1, Generation = 0 };
            Show();
        }
        Show();
        var refresh = ActionButton("List windows", async () =>
        {
            if (!await ConfirmAsync("List source windows?", "Read window titles and sizes once. No pixels are shown until you open a live crop.", "List")) return;
            var result = await DesktopSnapshot("mosaic");
            generation = result.GetProperty("generation").GetUInt64();
            source.ItemsSource = result.GetProperty("windows").EnumerateArray().Select(w => $"{w.GetProperty("title")}   ·   {w.GetProperty("size")}").ToArray();
            source.SelectedIndex = source.Items.Count > 0 ? 0 : -1;
            Unbind();
        });
        var clear = ActionButton("Clear titles", async () =>
        {
            await CallAsync(new { op = "desk.clear", tool = "mosaic" });
            source.ItemsSource = null;
            Unbind();
        });
        var addCrop = ActionButton("Add crop", () =>
        {
            int[] region = [Number(left), Number(top), Number(width), Number(height)];
            if (region[0] + region[2] > 100 || region[1] + region[3] > 100)
                throw new InvalidOperationException("The selected area extends beyond the source window.");
            return Add(Bound(new("Crop", region)));
        });
        var show = ActionButton("Open live board…", () => WhileBusyAsync(async () =>
        {
            var tiles = board.ToArray();
            if (tiles.Length == 0 || tiles.Any(tile => tile.Kind == "Crop" && tile.Index < 0))
                throw new InvalidOperationException("Add tiles and bind every crop to a current source.");
            int count = Number(columns);
            var review = Editor("Live contents", "", true);
            review.Height = 165;
            review.Text = string.Join("\r\n", tiles.Select(tile => tile.Description));
            string message = "Replace the current live board. Views can expose changing private content until closed. Press Ctrl+H in the live board to hide it. No images are saved.";
            if (tiles.Any(tile => tile.Kind == "Load")) message += " CPU and physical memory counters will be sampled once a second only while this board is open.";
            if (!await ReviewDialogAsync("Show this board?", Stack(review, Body(message)), "Open live board")) return;
            var checkedTiles = new List<(LiveTile, nint)>();
            foreach (var tile in tiles)
            {
                var hwnd = tile.Kind == "Crop" ? await CheckedWindowAsync("mosaic", tile.Generation, tile.Index) : 0;
                checkedTiles.Add((tile, hwnd));
            }
            if (!tiles.SequenceEqual(board) || columns.Value != count) throw new InvalidOperationException("The board changed. Review it again.");
            var next = new CropOverlay(this, checkedTiles, count, pin.IsChecked == true);
            Stop();
            overlay = next;
        }), true);
        async Task<bool> CanReplace() => !dirty || board.Count == 0
            || await ConfirmAsync("Discard the edited layout?", "The active live board is unchanged until you open another one.", "Discard");
        void Saved(JsonElement data)
        {
            layouts.Children.Clear();
            saved.Clear();
            foreach (var entry in data.EnumerateObject())
            {
                string label = entry.Name;
                saved[label] = entry.Value;
                var use = ActionButton("Load", async () =>
                {
                    if (!await CanReplace()) return;
                    var draft = entry.Value.GetProperty("tiles").EnumerateArray().Select(LiveTile.Load).ToArray();
                    board.Clear();
                    board.AddRange(draft);
                    name.Text = label;
                    columns.Value = entry.Value.GetProperty("columns").GetInt32();
                    dirty = false;
                    Show();
                });
                var delete = ActionButton("Delete…", async () =>
                {
                    if (await ConfirmAsync("Delete saved layout?", label, "Delete"))
                        Saved(await CallAsync(new { op = "desk.removeBoard", name = label, previous = entry.Value, requested = true, confirmed = true }));
                });
                layouts.Children.Add(Row(Label(label), Caption($"{entry.Value.GetProperty("tiles").GetArrayLength()} tiles"), Bar(use, delete)));
            }
            if (layouts.Children.Count == 0) layouts.Children.Add(Body("No saved layouts."));
        }
        columns.ValueChanged += (_, _) => { dirty = true; Draw(); };
        var save = ActionButton("Save layout…", async () =>
        {
            string title = name.Text.Trim();
            JsonElement? previous = saved.TryGetValue(title, out var existing) ? existing : null;
            if (!await ConfirmAsync(previous.HasValue ? $"Replace “{title}”?" : "Save the layout and notes?",
                "Data is protected for this Windows account. Window names, handles, images and timer progress are not saved. Bind sources again after loading.",
                previous.HasValue ? "Replace" : "Save")) return;
            var selection = board.ToArray();
            int count = Number(columns);
            Saved(await CallAsync(new { op = "desk.saveBoard", name = title, previous, requested = true, confirmed = true,
                board = new { columns = count, tiles = selection.Select(item => item.Save()).ToArray() } }));
            if (selection.SequenceEqual(board) && count == columns.Value) dirty = false;
        });
        var reset = LocalButton("Arrange in grid", () =>
        {
            for (int i = 0; i < board.Count; i++) board[i] = board[i] with { Place = null };
            dirty = true;
            Show();
        });
        return Scroll(Body("Create a live grid using Windows desktop thumbnails. Minimized or protected sources may freeze or appear blank."),
            Card(Stack(Bar(refresh, clear), source, Columns(left, top, width, height), addCrop,
                Caption("Refresh or Clear titles unbinds draft crops. Choose a source, then Bind to assign it."))),
            Card(Stack(Heading("Widgets"), Bar(ActionButton("Local clock", () => Add(new("Clock"))),
                ActionButton("UTC clock", () => Add(new("Clock", Utc: true))), ActionButton("System load", () => Add(new("Load")))),
                Columns(minutes, seconds, ActionButton("Add timer", () => Add(new("Countdown", Seconds: Number(minutes) * 60 + Number(seconds))))),
                note, Caption("Use # headings, - lists, **bold**, _italic_ or `code`."), ActionButton("Add note", () => Add(new("Note", Text: note.Text), true)))),
            Card(Stack(Columns(columns, reset), map, Caption("Edit each tile to change its settings or position it manually. Arrange in grid resets manual positions."),
                cards, pin, Bar(show, LocalButton("Stop board", Stop), ActionButton("Clear layout", async () =>
            {
                if (await CanReplace()) { board.Clear(); dirty = false; Show(); }
            })))),
            Card(Stack(name, Bar(save, ActionButton("Load saved layouts", async () =>
                Saved(await CallAsync(new { op = "desk.boards", requested = true })))), layouts)));
    }
}
