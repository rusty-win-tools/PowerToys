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
    private static void DrawMarks(Canvas pad, JsonElement marks)
    {
        pad.Children.Clear();
        foreach (var item in marks.EnumerateArray())
        {
            var at = item.GetProperty("at");
            double x = at[0].GetDouble(), y = at[1].GetDouble();
            double width = item.GetProperty("width").GetDouble();
            var c = item.GetProperty("color");
            var paint = new SolidColorBrush(Color.FromArgb(c[3].GetByte(), c[0].GetByte(), c[1].GetByte(), c[2].GetByte()));
            if (item.TryGetProperty("end", out var end))
            {
                pad.Children.Add(new Line
                {
                    X1 = x, Y1 = y, X2 = end[0].GetDouble(), Y2 = end[1].GetDouble(),
                    Stroke = paint, StrokeThickness = width, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round
                });
            }
            else
            {
                double radius = item.GetProperty("radius").GetDouble();
                var shape = new Ellipse
                {
                    Width = 2 * radius, Height = 2 * radius, StrokeThickness = width,
                    Fill = width == 0 ? paint : null, Stroke = width > 0 ? paint : null
                };
                Canvas.SetLeft(shape, x - radius);
                Canvas.SetTop(shape, y - radius);
                pad.Children.Add(shape);
            }
        }
    }

    private FrameworkElement PointerEffects()
    {
        var pad = new Canvas { Height = 226 };
        AutomationProperties.SetName(pad, "Move across the preview pad to try the selected pointer effect.");
        var effect = Choice("Effect", "Ribbon", "Stars", "Bubbles", "Flowers", "Echo", "Confetti");
        var theme = Choice("Preview surface", "Midnight", "Plum", "Lagoon", "Paper");
        var intensity = NumberField("Intensity", 88, 15, 100);
        var size = NumberField("Size (%)", 105, 50, 160);
        var tail = NumberField("Trail (ms)", 710, 200, 1400);
        var red = NumberField("Red", 255, 0, 255);
        var green = NumberField("Green", 115, 0, 255);
        var blue = NumberField("Blue", 193, 0, 255);
        var reduced = new CheckBox { Content = "Reduce motion and use a shorter trail" };
        var name = LineField("Look name", limit: 24);
        var gallery = Choice("Presets and saved looks");
        var duration = Choice("Desktop effect (seconds)", "15", "30", "60", "120");
        var status = Body("Desktop effect off. Try the preview below before starting.");
        var monitor = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(500) };
        var animation = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(44) };
        var points = new List<double[]>();
        JsonElement[] presets = [], looks = [];
        int version = 0;
        bool active = false, checking = false, drawing = false;
        ulong last = 0;

        void LookChanged()
        {
            ++version;
            animation.Stop();
            points.Clear();
            pad.Children.Clear();
            var color = theme.SelectedIndex switch
            {
                1 => Color.FromArgb(255, 66, 25, 73),
                2 => Color.FromArgb(255, 0, 55, 68),
                3 => Color.FromArgb(255, 249, 246, 232),
                _ => Color.FromArgb(255, 17, 28, 43)
            };
            pad.Background = new SolidColorBrush(color);
        }
        object Look() => new
        {
            effect = Picked(effect), theme = Picked(theme), color = new[] { Number(red), Number(green), Number(blue) },
            intensity = Number(intensity), size = Number(size), tail_ms = Number(tail)
        };
        void Update()
        {
            gallery.ItemsSource = presets.Select(item => item.GetProperty("name").ToString()).Concat(
                looks.Select(item => "Saved · " + item.GetProperty("name"))).ToArray();
            gallery.SelectedIndex = gallery.Items.Count > 0 ? 0 : -1;
        }
        var load = ActionButton("Load looks", async () =>
        {
            presets = (await CallAsync(new { op = "pointer.gallery" })).EnumerateArray().ToArray();
            looks = (await CallAsync(new { op = "pointer.load", requested = true })).EnumerateArray().ToArray();
            Update();
        });
        var use = ActionButton("Use look", () =>
        {
            if (gallery.SelectedIndex < 0) throw new InvalidOperationException("Load and choose a look first.");
            var look = presets.Concat(looks).ElementAt(gallery.SelectedIndex).GetProperty("look");
            effect.SelectedItem = look.GetProperty("effect").ToString();
            theme.SelectedItem = look.GetProperty("theme").ToString();
            var color = look.GetProperty("color");
            red.Value = color[0].GetInt32();
            green.Value = color[1].GetInt32();
            blue.Value = color[2].GetInt32();
            size.Value = look.GetProperty("size").GetInt32();
            intensity.Value = look.GetProperty("intensity").GetInt32();
            tail.Value = look.GetProperty("tail_ms").GetInt32();
            LookChanged();
            return Task.CompletedTask;
        });
        var add = ActionButton("Save look", async () =>
        {
            looks = (await CallAsync(new { op = "pointer.add", requested = true, confirmed = true, name = name.Text, look = Look() })).EnumerateArray().ToArray();
            Update();
            gallery.SelectedIndex = gallery.Items.Count - 1;
            name.Text = "";
        });
        var remove = ActionButton("Delete…", async () =>
        {
            int i = gallery.SelectedIndex - presets.Length;
            if (i < 0 || i >= looks.Length) throw new InvalidOperationException("Select a saved look, not a preset.");
            string title = looks[i].GetProperty("name").ToString();
            if (!await ConfirmAsync("Delete this look?", title, "Delete")) return;
            looks = (await CallAsync(new
            {
                op = "pointer.remove", name = title, look = looks[i].GetProperty("look"), requested = true, confirmed = true
            })).EnumerateArray().ToArray();
            Update();
        });
        async Task Preview()
        {
            if (drawing) return;
            ulong age = GetTickCount64() - last;
            if (hostIndex != ToolPage("pointer") || age > 1450 || points.Count == 0 || hostCheckingClose || hostDialog)
            {
                LookChanged();
                return;
            }
            int request = version;
            drawing = true;
            try
            {
                var marks = await CallAsync(new { op = "pointer.preview", points = points.ToArray(), age, look = Look(), reduced = reduced.IsChecked == true });
                if (request != version) return;
                DrawMarks(pad, marks);
                if (marks.GetArrayLength() == 0) animation.Stop();
            }
            catch
            {
                animation.Stop();
                throw;
            }
            finally { drawing = false; }
        }
        animation.Tick += async (_, _) => await GuardAsync(Preview);
        pad.SizeChanged += (_, _) => pad.Clip = new RectangleGeometry { Rect = new Windows.Foundation.Rect(0, 0, pad.ActualWidth, pad.Height) };
        pad.PointerMoved += (_, e) =>
        {
            var p = e.GetCurrentPoint(pad).Position;
            ulong now = GetTickCount64();
            if (now - last > 180) points.Clear();
            if (now - last < 14) return;
            last = now;
            if (points.Count == 90) points.RemoveAt(0);
            points.Add([p.X, p.Y]);
            animation.Start();
        };
        var demo = ActionButton("Preview curve", async () =>
        {
            points.Clear();
            for (int i = 0; i < 32; i++)
                points.Add([pad.ActualWidth * (0.12 + 0.76 * i / 31), 115 + 60 * Math.Cos(i * 0.25)]);
            last = GetTickCount64();
            await Preview();
            animation.Start();
        });
        void Monitor(JsonElement result)
        {
            status.Text = result.GetProperty("message").ToString();
            active = result.GetProperty("active").GetBoolean();
            if (active) monitor.Start(); else monitor.Stop();
        }
        var start = ActionButton("Start desktop effect…", () => WhileBusyAsync(async () =>
        {
            if (active) throw new InvalidOperationException("Stop the current effect first.");
            int seconds = int.Parse(Picked(duration));
            if (!await ConfirmAsync("Show a temporary desktop trail?",
                $"Use {Picked(effect)} for {seconds} seconds. The effect reads pointer positions while running, never clicks or records them, and ends on timeout, Ctrl+Alt+Shift+F9, Stop, or exit.", "Start")) return;
            Monitor(await CallAsync(new { op = "pointer.start", requested = true, confirmed = true, seconds, look = Look(), reduced = reduced.IsChecked == true }));
        }), true);
        var stop = ActionButton("Stop", async () => Monitor(await CallAsync(new { op = "pointer.stop" })));
        monitor.Tick += async (_, _) =>
        {
            if (checking || !active || hostCheckingClose) return;
            checking = true;
            try
            {
                await GuardAsync(async () =>
                {
                    try { Monitor(await CallAsync(new { op = "pointer.status" })); }
                    catch { monitor.Stop(); active = false; status.Text = "Effect ended."; throw; }
                });
            }
            finally { checking = false; }
        };
        foreach (var option in new[] { theme, effect }) option.SelectionChanged += (_, _) => LookChanged();
        foreach (var option in new[] { intensity, size, tail, red, green, blue }) option.ValueChanged += (_, _) => LookChanged();
        reduced.Click += (_, _) => LookChanged();
        liveChecks.Add(() => active);
        cleanup.Add(monitor.Stop);
        cleanup.Add(animation.Stop);
        LookChanged();
        return Scroll(Bar(start, stop), status, Card(Stack(pad, Bar(demo, Caption("Or move your pointer across the pad.")))),
            Card(Stack(Columns(effect, theme, duration), Columns(intensity, size, tail), Columns(red, green, blue), reduced)),
            Card(Stack(gallery, Bar(load, use, remove), name, add)));
    }
}
