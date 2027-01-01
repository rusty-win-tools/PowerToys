using System.Runtime.InteropServices;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Windows.System;
using Windows.UI;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private enum Pick { Ink, A, B }

    private readonly DispatcherTimer pickTimer = new() { Interval = TimeSpan.FromMilliseconds(100) };
    private readonly Button cancelInk = new() { Content = "Cancel pick", Visibility = Visibility.Collapsed };
    private readonly Button cancelPoint = new() { Content = "Cancel", Visibility = Visibility.Collapsed };
    private readonly TextBlock mixerStatus = Body("");
    private readonly TextBlock rulerStatus = Body("");
    private readonly StackPanel mixerOutput = new() { Spacing = 12 };
    private readonly TextBox ink = ColorField("Ink", "#143963"), paper = ColorField("Paper", "#FFFFFF");
    private Color inkColor = Microsoft.UI.Colors.Black, paperColor = Microsoft.UI.Colors.White;
    private readonly NumberBox ax = Coordinate("A · x"), ay = Coordinate("A · y"), bx = Coordinate("B · x"), by = Coordinate("B · y");
    private readonly Canvas diagram = new() { Height = 185, Visibility = Visibility.Collapsed };
    private readonly TextBlock readout = Heading("Set points A and B");
    private readonly Button copyMeasure = new() { Content = "Copy measurement", IsEnabled = false };
    private string measurement = "";
    private Pick? pending;
    private ulong due;
    private int pickVersion, compareVersion, measureVersion;
    private bool picking, updatingPoints;

    // Match the Rust clock, including time asleep, so suspended picks always expire.
    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern ulong GetTickCount64();

    private static TextBox ColorField(string label, string initial) => new()
    {
        Header = label, Text = initial, MaxLength = 100, IsSpellCheckEnabled = false, IsTextPredictionEnabled = false
    };

    private static NumberBox Coordinate(string name) => new()
    {
        Header = name, Minimum = int.MinValue, Maximum = int.MaxValue, PlaceholderText = "Not set",
        SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Compact
    };

    private void CancelPick()
    {
        ++pickVersion;
        pending = null;
        pickTimer.Stop();
        cancelInk.Visibility = cancelPoint.Visibility = Visibility.Collapsed;
        mixerStatus.Text = "F8 or Pick reads only the pixel under your pointer. Keep the toolbox in front.";
        rulerStatus.Text = "Enter desktop pixel coordinates, or point anywhere and press F8 for A and F9 for B while this window has focus.";
    }

    private void Arm(Pick pick)
    {
        if (picking) return;
        CancelPick();
        pending = pick;
        (pick == Pick.Ink ? cancelInk : cancelPoint).Visibility = Visibility.Visible;
        due = GetTickCount64() + 3000;
        ShowCountdown(pick, 3000);
        pickTimer.Start();
    }

    private void ShowCountdown(Pick pick, long ms)
    {
        var status = pick == Pick.Ink ? mixerStatus : rulerStatus;
        status.Text = $"{(pick == Pick.Ink ? "Ink pixel" : $"Point {pick}")} in {ms / 1000.0:F1} s   ·   Move the pointer, keep this app in front. Esc cancels.";
    }

    private async Task PickAsync(Pick pick, ulong at)
    {
        if (picking || hostCheckingClose || hostDialog || hostClosing) return;
        CancelPick();
        int version = pickVersion;
        picking = true;
        try
        {
            var reply = await CallAsync(new
            {
                op = "capture", requested = true, kind = pick == Pick.Ink ? "pixel" : "point",
                owner = Hwnd.ToInt64(), at
            });
            if (pickVersion != version) return;
            if (pick == Pick.Ink)
            {
                ink.Text = reply.ToString();
                await CompareAsync();
            }
            else
            {
                var point = Coordinates(reply);
                if (pick == Pick.A) await SetPointsAsync(point, PointAt(bx, by));
                else await SetPointsAsync(PointAt(ax, ay), point);
            }
        }
        finally { picking = false; }
    }

    private void BuildMixer()
    {
        cancelInk.Click += (_, _) => CancelPick();
        cancelPoint.Click += (_, _) => CancelPick();
        pickTimer.Tick += async (_, _) =>
        {
            if (pending is not Pick pick || hostDialog || hostCheckingClose || hostClosing)
            {
                CancelPick();
                return;
            }
            long remaining = (long)due - (long)GetTickCount64();
            if (remaining > 0) ShowCountdown(pick, remaining);
            else if (remaining <= -1000)
            {
                CancelPick();
                Notify("The timer expired while inactive. Nothing was captured.");
            }
            else await GuardAsync(() => PickAsync(pick, due));
        };
        Root.KeyDown += async (_, e) =>
        {
            if (hostDialog || hostClosing || hostCheckingClose || e.KeyStatus.WasKeyDown) return;
            Pick? pick = (hostIndex, e.Key) switch
            {
                (2, VirtualKey.F8) => Pick.Ink,
                (4, VirtualKey.F8) => Pick.A,
                (4, VirtualKey.F9) => Pick.B,
                _ => null
            };
            if (pick.HasValue)
            {
                e.Handled = true;
                await GuardAsync(() => PickAsync(pick.Value, GetTickCount64()));
            }
            else if (pending != null && e.Key == VirtualKey.Escape)
            {
                e.Handled = true;
                CancelPick();
            }
        };
        foreach (var field in new[] { ink, paper })
        {
            field.TextChanging += (_, _) =>
            {
                ++compareVersion;
                mixerOutput.Children.Clear();
            };
            field.KeyDown += async (_, e) =>
            {
                if (e.Key != VirtualKey.Enter) return;
                e.Handled = true;
                await GuardAsync(CompareAsync);
            };
        }
        var edit = Card(Stack(
            RustyUi.Pair(ColorInput(ink), ColorInput(paper), 560),
            Note("Enter #RGB, #RRGGBB, rgb(…) or hsl(…) and select Apply."),
            Bar(ActionButton("Apply", CompareAsync, true), ActionButton("Swap", async () =>
            {
                (ink.Text, paper.Text) = (paper.Text, ink.Text);
                await CompareAsync();
            }))));
        var commands = Bar(LocalButton("Pick ink in 3 s", () => Arm(Pick.Ink)), cancelInk);
        AddTool(1, new ScrollViewer { Content = Stack(mixerStatus, edit, mixerOutput) }, commands, CompareAsync);
    }

    private Grid ColorInput(TextBox field)
    {
        var choose = new Button { Content = "Choose", VerticalAlignment = VerticalAlignment.Bottom };
        AutomationProperties.SetName(choose, $"Choose {field.Header} color");
        choose.Click += (_, _) =>
        {
            CancelPick();
            var picker = new ColorPicker { IsAlphaEnabled = false, Color = field == ink ? inkColor : paperColor };
            var flyout = new Flyout();
            flyout.Content = Stack(picker, ActionButton("Use this color", async () =>
            {
                var color = picker.Color;
                flyout.Hide();
                field.Text = $"#{color.R:X2}{color.G:X2}{color.B:X2}";
                await CompareAsync();
            }, true));
            flyout.ShowAt(choose);
        };
        var result = new Grid { ColumnSpacing = 8 };
        result.ColumnDefinitions.Add(new());
        result.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        Grid.SetColumn(choose, 1);
        result.Children.Add(field);
        result.Children.Add(choose);
        return result;
    }

    private static Color ColorFrom(JsonElement item)
    {
        var channels = Coordinates(item.GetProperty("channels"));
        return Color.FromArgb(255, (byte)channels[0], (byte)channels[1], (byte)channels[2]);
    }

    private Border Formats(string name, JsonElement color)
    {
        var formats = Stack(Heading(name));
        foreach (string key in new[] { "hex", "rgb", "hsl" })
        {
            string value = color.GetProperty(key).ToString();
            var button = IconButton("\uE8C8", $"Copy {name} {key.ToUpperInvariant()}");
            button.Click += async (_, _) => await GuardAsync(() => CopyAsync(value));
            var format = RustyUi.Cell(key.ToUpperInvariant(), muted: true);
            format.Width = 36;
            formats.Children.Add(Row(format, Body(value), button));
        }
        return Card(formats);
    }

    private async Task CompareAsync()
    {
        int version = ++compareVersion;
        var data = await CallAsync(new { op = "compare", ink = ink.Text, paper = paper.Text });
        if (version != compareVersion) return;
        var fg = data.GetProperty("ink");
        var bg = data.GetProperty("paper");
        inkColor = ColorFrom(fg);
        paperColor = ColorFrom(bg);
        Grid Verdict(string label, string key)
        {
            var verdict = RustyUi.Cell(data.GetProperty(key).GetBoolean() ? "Pass" : "Fail");
            verdict.TextAlignment = TextAlignment.Right;
            return RustyUi.Cells((Body(label), 2.5), (verdict, 1));
        }
        var example = new TextBlock
        {
            Text = "Aa    The quick brown fox", FontSize = 26, TextWrapping = TextWrapping.Wrap,
            Foreground = new SolidColorBrush(inkColor), HorizontalAlignment = HorizontalAlignment.Center
        };
        var swatch = new Border
        {
            Child = example, Background = new SolidColorBrush(paperColor),
            Padding = new Thickness(24), CornerRadius = new CornerRadius(8)
        };
        mixerOutput.Children.Clear();
        var checks = Stack(Heading($"Contrast   {data.GetProperty("ratio")}"),
            Verdict("WCAG AA · normal text", "normal"), Verdict("WCAG AA · large text", "large"),
            Verdict("WCAG AAA · normal text", "enhanced"));
        checks.Spacing = 5;
        example.VerticalAlignment = VerticalAlignment.Center;
        mixerOutput.Children.Add(Card(RustyUi.Pair(swatch, checks, 570, 1.1)));
        mixerOutput.Children.Add(RustyUi.Pair(Formats("Ink", fg), Formats("Paper", bg), 610));
    }

    private void BuildRuler()
    {
        foreach (var coordinate in new[] { ax, ay, bx, by })
            coordinate.ValueChanged += async (_, _) => { if (!updatingPoints) await GuardAsync(MeasureAsync); };
        copyMeasure.Click += async (_, _) => await GuardAsync(() => CopyAsync(measurement));
        var controls = Bar(copyMeasure,
            ActionButton("Swap ends", () => SetPointsAsync(PointAt(bx, by), PointAt(ax, ay))),
            ActionButton("Clear", () => SetPointsAsync(null, null)));
        var commands = Bar(LocalButton("Mark A in 3 s", () => Arm(Pick.A)), LocalButton("Mark B in 3 s", () => Arm(Pick.B)),
            cancelPoint);
        readout.TextWrapping = TextWrapping.Wrap;
        diagram.SizeChanged += (_, _) => DrawRuler();
        var ruler = Stack(rulerStatus, RustyUi.Pair(Card(Columns(ax, ay)), Card(Columns(bx, by)), 760),
            Card(Stack(readout, diagram, Note("Angle runs clockwise from right. Distance is a coordinate difference, not an inclusive pixel count."))), controls);
        AddTool(3, new ScrollViewer { Content = ruler }, commands);
    }

    private static int[]? PointAt(NumberBox x, NumberBox y) =>
        double.IsInteger(x.Value) && double.IsInteger(y.Value) ? [(int)x.Value, (int)y.Value] : null;

    private async Task SetPointsAsync(int[]? a, int[]? b)
    {
        CancelPick();
        updatingPoints = true;
        try
        {
            ax.Value = a == null ? double.NaN : a[0];
            ay.Value = a == null ? double.NaN : a[1];
            bx.Value = b == null ? double.NaN : b[0];
            by.Value = b == null ? double.NaN : b[1];
        }
        finally { updatingPoints = false; }
        await MeasureAsync();
    }

    private async Task MeasureAsync()
    {
        int version = ++measureVersion;
        var a = PointAt(ax, ay);
        var b = PointAt(bx, by);
        copyMeasure.IsEnabled = false;
        measurement = "";
        diagram.Visibility = ShowIf(a != null && b != null);
        DrawRuler();
        if (a == null || b == null)
        {
            readout.Text = "Set both points using whole pixels";
            return;
        }
        var data = await CallAsync(new { op = "measure", a, b });
        if (version != measureVersion) return;
        readout.Text = $"{data.GetProperty("distance")}    ·    {data.GetProperty("offset")}    ·    {data.GetProperty("angle")}";
        measurement = $"A ({a[0]}, {a[1]}) → B ({b[0]}, {b[1]}): {readout.Text}";
        copyMeasure.IsEnabled = true;
    }

    private void DrawRuler()
    {
        diagram.Children.Clear();
        if (PointAt(ax, ay) == null || PointAt(bx, by) == null || diagram.ActualWidth < 64) return;
        double dx = bx.Value - ax.Value, dy = by.Value - ay.Value;
        double scale = Math.Min((diagram.ActualWidth - 54) / Math.Max(1, Math.Abs(dx)), (diagram.Height - 54) / Math.Max(1, Math.Abs(dy)));
        double x = (diagram.ActualWidth - dx * scale) / 2, y = (diagram.Height - dy * scale) / 2;
        double endX = x + dx * scale, endY = y + dy * scale;
        void Segment(double x1, double y1, double x2, double y2, double opacity)
        {
            diagram.Children.Add(new Line { X1 = x1, Y1 = y1, X2 = x2, Y2 = y2, Stroke = Accent, StrokeThickness = 2, Opacity = opacity });
        }
        void Marker(string label, double px, double py)
        {
            var badge = new Border
            {
                Child = new TextBlock { Text = label, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center },
                CornerRadius = new CornerRadius(17), Background = Tint, Width = 34, Height = 34
            };
            Canvas.SetLeft(badge, px - 17);
            Canvas.SetTop(badge, py - 17);
            diagram.Children.Add(badge);
        }
        if (dx == 0 && dy == 0) Marker("A/B", x, y);
        else
        {
            Segment(x, y, endX, y, .3);
            Segment(endX, y, endX, endY, .3);
            Segment(x, y, endX, endY, 1);
            Marker("A", x, y);
            Marker("B", endX, endY);
        }
    }
}
