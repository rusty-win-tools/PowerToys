using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Windows.UI;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private FrameworkElement PictureTool(string key)
    {
        bool canvas = key == "canvas", reading = key == "lens";
        var picture = new Image { Stretch = Stretch.Fill };
        var guides = new Canvas { IsHitTestVisible = false };
        var surface = new Grid { Children = { picture, guides }, Visibility = Visibility.Collapsed };
        var viewport = new ScrollViewer
        {
            Content = surface, Height = 330, ZoomMode = ZoomMode.Enabled, MinZoomFactor = 0.25f, MaxZoomFactor = 16,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Auto, VerticalScrollBarVisibility = ScrollBarVisibility.Auto
        };
        var x1 = NumberField("A · x", 0, 0, 16383);
        var y1 = NumberField("A · y", 0, 0, 16383);
        var x2 = NumberField("B · x", 0, 0, 16383);
        var y2 = NumberField("B · y", 0, 0, 16383);
        var coordinates = Columns(x1, y1, x2, y2);
        var status = Body("Choose a local picture or select a screen region. No image is saved automatically.");
        var output = Stack();
        var imageSize = Caption("");
        var crop = new CheckBox { Content = "Read only the A–B rectangle" };
        var mode = Choice("Read", "Text", "Table", "QR codes");
        var tolerance = NumberField("Color tolerance", 8, 0, 255);
        var edit = Choice("Edit", "Cover", "Box", "Line", "Highlight", "Crop", "Resize", "Rotate right", "Flip horizontal");
        var weight = NumberField("Line weight", 3, 1, 15);
        var color = Choice("Color", "Black", "White", "Rose", "Sky", "Gold");
        int[][] palette = [[0, 0, 0], [255, 255, 255], [235, 35, 80], [28, 159, 255], [255, 206, 28]];
        var width = NumberField("Width (px)", 1280, 1, 16384);
        var height = NumberField("Height (px)", 720, 1, 16384);
        var resize = Columns(width, height);
        var paint = Columns(weight, color);
        int w = 0, h = 0, pointVersion = 0;
        ulong? revision = null;
        bool dragging = false, dirty = false, changing = false, running = false;
        unsavedChecks.Add(() => dirty);
        var undoEdit = new Button { Content = "Undo", IsEnabled = false };
        var redoEdit = new Button { Content = "Redo", IsEnabled = false };
        undoEdit.Click += async (_, _) => await GuardAsync(() => Change("image.undo"));
        redoEdit.Click += async (_, _) => await GuardAsync(() => Change("image.redo"));
        int[] A() => [Number(x1), Number(y1)];
        int[] B() => [Number(x2), Number(y2)];
        void Mark()
        {
            if (changing || w == 0) return;
            ++pointVersion;
            output.Children.Clear();
            guides.Children.Clear();
            if (!new[] { x1, y1, x2, y2 }.All(n => double.IsInteger(n.Value))) return;
            double sx = surface.Width / w, sy = surface.Height / h;
            var box = new Rectangle
            {
                Width = (Math.Abs(x1.Value - x2.Value) + 1) * sx, Height = (Math.Abs(y1.Value - y2.Value) + 1) * sy,
                Stroke = new SolidColorBrush(Microsoft.UI.Colors.DeepSkyBlue), StrokeThickness = 1.5, StrokeDashArray = [3, 2]
            };
            Canvas.SetLeft(box, Math.Min(x1.Value, x2.Value) * sx);
            Canvas.SetTop(box, Math.Min(y1.Value, y2.Value) * sy);
            guides.Children.Add(box);
            foreach (var (x, y, name) in new[] { (x1.Value, y1.Value, "A"), (x2.Value, y2.Value, "B") })
            {
                var marker = new Border
                {
                    Background = new SolidColorBrush(Microsoft.UI.Colors.Black), CornerRadius = new CornerRadius(5),
                    Child = new TextBlock { Text = name, Foreground = new SolidColorBrush(Microsoft.UI.Colors.White), Margin = new Thickness(4, 0, 4, 0) }
                };
                Canvas.SetLeft(marker, Math.Max(0, Math.Min((x + 0.5) * sx, surface.Width - 20)));
                Canvas.SetTop(marker, Math.Max(0, Math.Min((y + 0.5) * sy, surface.Height - 21)));
                guides.Children.Add(marker);
            }
        }
        foreach (var control in new[] { x1, y1, x2, y2 }) control.ValueChanged += (_, _) => Mark();
        void Point(Windows.Foundation.Point p, bool start)
        {
            changing = true;
            double x = Math.Clamp(Math.Floor(p.X * w / surface.Width), 0, w - 1);
            double y = Math.Clamp(Math.Floor(p.Y * h / surface.Height), 0, h - 1);
            if (start) { x1.Value = x; y1.Value = y; }
            x2.Value = x;
            y2.Value = y;
            changing = false;
            Mark();
        }
        surface.PointerPressed += (_, e) =>
        {
            if (running || w == 0 || !e.GetCurrentPoint(surface).Properties.IsLeftButtonPressed) return;
            dragging = surface.CapturePointer(e.Pointer);
            Point(e.GetCurrentPoint(surface).Position, true);
            e.Handled = true;
        };
        surface.PointerMoved += (_, e) => { if (dragging && w != 0) Point(e.GetCurrentPoint(surface).Position, false); };
        surface.PointerReleased += (_, e) =>
        {
            if (!dragging || w == 0) return;
            dragging = false;
            Point(e.GetCurrentPoint(surface).Position, false);
            surface.ReleasePointerCapture(e.Pointer);
        };
        surface.PointerCaptureLost += (_, _) => dragging = false;
        async Task Busy(Func<Task> task)
        {
            if (running) return;
            running = true;
            try { await WhileBusyAsync(task); }
            finally { running = false; }
        }
        async Task SetImage(JsonElement state, bool unsaved)
        {
            if (state.TryGetProperty("canceled", out _)) return;
            var bitmap = await BitmapAsync(state.GetProperty("png").ToString());
            var dimensions = Coordinates(state.GetProperty("size"));
            (w, h) = (dimensions[0], dimensions[1]);
            dirty = unsaved;
            revision = state.GetProperty("revision").GetUInt64();
            changing = true;
            x1.Maximum = x2.Maximum = w - 1;
            y1.Maximum = y2.Maximum = h - 1;
            x1.Value = y1.Value = 0;
            x2.Value = w - 1;
            y2.Value = h - 1;
            width.Value = w;
            height.Value = h;
            double scale = Math.Min(1, Math.Min(680.0 / w, 318.0 / h));
            surface.Width = w * scale;
            surface.Height = h * scale;
            picture.Source = bitmap;
            surface.Visibility = Visibility.Visible;
            viewport.ChangeView(0, 0, 1f);
            undoEdit.IsEnabled = state.GetProperty("undo").GetBoolean();
            redoEdit.IsEnabled = state.GetProperty("redo").GetBoolean();
            imageSize.Text = $"{w} × {h} px   ·   {w * h / 1_000_000.0:F1} MP";
            changing = false;
            Mark();
            status.Text = "Drag from A to B, or enter inclusive pixel coordinates. Blue guides and labels are never exported.";
        }
        async Task Load(bool capture)
        {
            if (dirty && !await ConfirmAsync("Replace the current picture?", "Unsaved changes will be discarded.", "Replace")) return;
            if (capture && !await ConfirmAsync("Select a screen region?",
                "The toolbox will hide and freeze the visible desktop in memory. Drag to select an area; Escape cancels. Only the selected area is kept in this session.",
                "Select region")) return;
            var data = capture
                ? await CallAsync(new { op = "image.capture", tool = key, owner = Hwnd.ToInt64(), at = GetTickCount64(), requested = true, confirmed = true })
                : await CallAsync(new { op = "image.read", tool = key, paths = Selection(key).Paths, requested = true });
            await SetImage(data, capture);
        }
        Task Change(string op) => Busy(async () =>
        {
            if (revision == null) throw new InvalidOperationException("Load a picture first.");
            if (op == "image.edit" && Picked(edit) == "Cover" && Math.Abs(x1.Value - x2.Value) + 1 == w && Math.Abs(y1.Value - y2.Value) + 1 == h &&
                !await ConfirmAsync("Cover the entire picture?", "Drag to select a smaller area instead, or confirm to fill the picture.", "Cover")) return;
            var data = await CallAsync(new
            {
                op, tool = key, revision, mode = Picked(edit), a = A(), b = B(), color = palette[color.SelectedIndex], weight = Number(weight),
                size = new[] { Number(width), Number(height) }
            });
            await SetImage(data, true);
        });
        async Task Read()
        {
            if (revision == null) throw new InvalidOperationException("Load a picture first.");
            int version = pointVersion;
            var data = await CallAsync(new { op = "image.extract", requested = true, tool = key, revision, mode = Picked(mode),
                crop = crop.IsChecked == true, a = A(), b = B() });
            if (pointVersion != version) return;
            var text = Editor("Extracted text", "No readable text found.", true);
            text.Text = data.GetProperty("text").ToString();
            output.Children.Clear();
            output.Children.Add(Card(Stack(Heading(data.GetProperty("info").ToString()), text, Bar(ActionButton("Copy", () => CopyAsync(text.Text)),
                ActionButton("Export", () => ExportTextAsync("extracted", text.Text, mode.SelectedIndex == 1 ? "tsv" : "txt"))))));
        }
        async Task Inspect()
        {
            if (revision == null) throw new InvalidOperationException("Load a picture first.");
            int version = pointVersion;
            var data = await CallAsync(new { op = "image.inspect", tool = key, revision, a = A(), b = B(), tolerance = Number(tolerance) });
            var comparison = data.GetProperty("comparison");
            var zoom = new List<FrameworkElement>();
            for (int i = 0; i < 2; i++)
            {
                var swatch = comparison.GetProperty(i == 0 ? "ink" : "paper");
                var bitmap = await BitmapAsync(data.GetProperty("zoom")[i].ToString());
                var sample = new Image { Source = bitmap, Height = 175 };
                AutomationProperties.SetName(sample, i == 0 ? "Magnified pixel A" : "Magnified pixel B");
                var pixels = Coordinates(data.GetProperty("span")[i]);
                zoom.Add(Card(Stack(sample,
                    new Border { Background = new SolidColorBrush(ColorFrom(swatch)), Height = 24 },
                    Body($"Similar color: {pixels[0]} px across, {pixels[1]} px down"), Formats(i == 0 ? "A" : "B", swatch))));
            }
            if (version != pointVersion) return;
            var distance = data.GetProperty("measure");
            string ratio = comparison.GetProperty("ratio").ToString();
            string result = $"Contrast {ratio}   ·   AA {(comparison.GetProperty("normal").GetBoolean() ? "pass" : "fail")}   ·   " +
                $"{distance.GetProperty("distance")} at {distance.GetProperty("angle")}   ·   {distance.GetProperty("offset")}   ·   " +
                $"Gaps {string.Join(" / ", Coordinates(data.GetProperty("gap")))} px";
            output.Children.Clear();
            output.Children.Add(Card(Stack(Body(result), ActionButton("Copy measurement", () => CopyAsync(result)))));
            output.Children.Add(Columns(zoom.ToArray()));
        }
        var tools = Stack();
        if (canvas)
        {
            void UpdateEdit()
            {
                resize.Visibility = ShowIf(edit.SelectedIndex == 5);
                paint.Visibility = ShowIf(edit.SelectedIndex < 4);
                weight.IsEnabled = edit.SelectedIndex is 1 or 2;
            }
            edit.SelectionChanged += (_, _) => UpdateEdit();
            UpdateEdit();
            tools.Children.Add(Card(Stack(Columns(edit, paint), resize, Bar(
                ActionButton("Apply edit", () => Change("image.edit"), true), undoEdit, redoEdit),
                Body("Cover replaces pixels with solid color. Highlight is translucent and does not hide sensitive data."))));
        }
        else if (reading) tools.Children.Add(Card(Stack(mode, crop, ActionButton("Extract locally", () => Busy(Read), true))));
        else tools.Children.Add(Card(Stack(tolerance, Caption("Color runs extend from each point. Transparency is compared against white."),
            ActionButton("Compare pixels", () => Busy(Inspect), true))));
        var save = ActionButton("Export PNG", () => Busy(async () =>
        {
            if (revision == null) throw new InvalidOperationException("Load a picture first.");
            if (await ExportAsync("picture", "png", (folder, filename) =>
                CallAsync(new { op = "image.export", tool = key, revision, folder, filename, confirmed = true }))) dirty = false;
        }));
        var clear = ActionButton("Discard picture", () => Busy(async () =>
        {
            if (dirty && !await ConfirmAsync("Discard picture?", "Unsaved changes will be lost.", "Discard")) return;
            await CallAsync(new { op = "image.clear", tool = key });
            dirty = false;
            revision = null;
            w = h = 0;
            picture.Source = null;
            imageSize.Text = "";
            output.Children.Clear();
            surface.Visibility = Visibility.Collapsed;
            undoEdit.IsEnabled = redoEdit.IsEnabled = false;
            status.Text = "Picture discarded.";
        }));
        return Scroll(InputPicker(key, "One PNG, JPEG, WebP or BMP · 64 MiB and 24 MP maximum."),
            Bar(ActionButton("Read selection", () => Busy(() => Load(false))), ActionButton("Select region…", () => Busy(() => Load(true))), save, clear),
            status, imageSize, viewport, Bar(
                LocalButton("Zoom out", () => viewport.ChangeView(null, null, Math.Max(0.25f, viewport.ZoomFactor / 1.5f))),
                LocalButton("Fit", () => viewport.ChangeView(0, 0, 1f)),
                LocalButton("Zoom in", () => viewport.ChangeView(null, null, Math.Min(16, viewport.ZoomFactor * 1.5f)))),
            coordinates, tools, output);
    }
}
