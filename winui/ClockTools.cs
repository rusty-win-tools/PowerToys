using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private static string Interval(long seconds) => $"{seconds / 3600:00}:{seconds / 60 % 60:00}:{seconds % 60:00}";

    private FrameworkElement FocusBlocks()
    {
        var work = NumberField("Focus (min)", 25, 1, 180);
        var rest = NumberField("Break (min)", 5, 1, 180);
        var rounds = NumberField("Rounds", 4, 1, 12);
        var plan = Columns(work, rest, rounds);
        var timeline = Stack();
        var title = Heading("Ready");
        var time = new TextBlock { FontSize = 48, HorizontalAlignment = HorizontalAlignment.Center };
        var progress = new ProgressBar { Maximum = 1 };
        bool active = false, paused = false, checking = false;
        int step = -1;
        var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(500) };
        var start = new Button { Content = "Start", Style = StyleFor("AccentButtonStyle") };
        var pause = new Button { Content = "Pause" };
        var skip = new Button { Content = "Next block" };
        var stop = new Button { Content = "Stop" };
        void ShowPlan()
        {
            timeline.Children.Clear();
            if (!new[] { work, rest, rounds }.All(n => double.IsInteger(n.Value))) return;
            int n = Number(rounds);
            for (int i = 0; i < n; i++)
            {
                var block = Label($"Round {i + 1}");
                var duration = Body($"{Number(work)} min focus" + (i + 1 == n ? "" : $"   ·   {Number(rest)} min break"));
                if (active && i == step / 2) { block.Foreground = Accent; duration.Foreground = Accent; }
                timeline.Children.Add(Columns(block, duration));
            }
            if (!active) time.Text = Interval((n * Number(work) + (n - 1) * Number(rest)) * 60);
        }
        async Task Run(string action)
        {
            if (checking || hostClosing) return;
            checking = true;
            try
            {
                var result = await CallAsync(new { op = "focus." + action, work = Number(work), rest = Number(rest), rounds = Number(rounds) });
                bool wasActive = active;
                paused = result.GetProperty("paused").GetBoolean();
                bool running = result.GetProperty("running").GetBoolean();
                active = running || paused;
                int next = result.GetProperty("step").GetInt32();
                string phase = result.GetProperty("kind").ToString();
                title.Text = active ? $"{phase}   ·   Round {next / 2 + 1} of {Number(rounds)}{(paused ? "   ·   Paused" : "")}" : phase;
                plan.IsHitTestVisible = !active;
                work.IsEnabled = rest.IsEnabled = rounds.IsEnabled = start.IsEnabled = !active;
                pause.IsEnabled = skip.IsEnabled = stop.IsEnabled = active;
                pause.Content = paused ? "Resume" : "Pause";
                if (wasActive && next != step && action != "stop") Notify(title.Text, InfoBarSeverity.Success);
                if (next != step || wasActive != active) { step = next; ShowPlan(); }
                long seconds = result.GetProperty("remaining").GetInt64();
                if (phase != "Ready") time.Text = Interval(seconds);
                progress.Value = active ? 1 - (double)seconds / Math.Max(1, result.GetProperty("duration").GetInt64()) : phase == "Complete" ? 1 : 0;
                if (running) timer.Start(); else timer.Stop();
            }
            finally { checking = false; }
        }
        start.Click += async (_, _) => await GuardAsync(() => Run("start"));
        pause.Click += async (_, _) => await GuardAsync(() => Run(paused ? "resume" : "pause"));
        skip.Click += async (_, _) => await GuardAsync(() => Run("skip"));
        stop.Click += async (_, _) => await GuardAsync(() => Run("stop"));
        timer.Tick += async (_, _) => await GuardAsync(() => Run("status"));
        liveChecks.Add(() => active);
        cleanup.Add(timer.Stop);
        foreach (var input in new[] { work, rest, rounds }) input.ValueChanged += (_, _) => ShowPlan();
        ShowPlan();
        pause.IsEnabled = skip.IsEnabled = stop.IsEnabled = false;
        return Scroll(Card(Stack(title, time, progress, Bar(start, pause, skip, stop))),
            Card(Stack(plan, Caption("The timer continues across toolbox pages. The final round ends without a break."), timeline)));
    }

    private FrameworkElement KeepAwake()
    {
        var mode = Choice("Stop mode", "Timer", "Until", "Manual");
        var minutes = NumberField("Minutes", 30, 1, 1440);
        var until = LineField("Local time (HH:MM)", "17:00", 5);
        var screen = new CheckBox { Content = "Keep the display on" };
        var guard = Choice("Power rule", "Plugged in", "Battery reserve", "None");
        var reserve = NumberField("Stop at (%)", 25, 5, 95);
        var process = Choice("Stop when this app exits", "No app condition");
        ulong? generation = null;
        bool active = false, checking = false, displayHeld = false;
        var message = Heading("No active request");
        var elapsed = Body("Nothing changes until you explicitly start a hold.");
        var history = Stack();
        var timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
        var stop = new Button { Content = "Release now" };
        var extend = new Button { Content = "Extend 15 min" };
        var display = new Button { Content = "Keep display on" };
        var start = new Button { Content = "Review and start…", Style = StyleFor("AccentButtonStyle") };
        var controls = Bar(stop, extend, display);
        controls.Visibility = Visibility.Collapsed;
        void Options()
        {
            minutes.Visibility = ShowIf(mode.SelectedIndex == 0);
            until.Visibility = ShowIf(mode.SelectedIndex == 1);
            reserve.IsEnabled = guard.SelectedIndex == 1;
        }
        mode.SelectionChanged += (_, _) => Options();
        guard.SelectionChanged += (_, _) => Options();
        Options();
        var apps = ActionButton("List running apps", async () =>
        {
            if (!await ConfirmAsync("List running apps?", "Read process names and identifiers in this Windows session once. No process is monitored until you start a hold.", "List")) return;
            var reply = await CallAsync(new { op = "awake.apps", requested = true });
            generation = reply.GetProperty("generation").GetUInt64();
            process.ItemsSource = reply.GetProperty("apps").EnumerateArray().Select(p => p.ToString()).Prepend("No app condition").ToArray();
            process.SelectedIndex = 0;
        });
        var clear = ActionButton("Clear list", async () =>
        {
            await CallAsync(new { op = "awake.clear" });
            generation = null;
            process.ItemsSource = new[] { "No app condition" };
            process.SelectedIndex = 0;
        });
        var settings = Stack(Columns(mode, minutes, until), Columns(guard, reserve), screen, process, Bar(apps, clear));
        async Task Power(string action)
        {
            if (checking || hostClosing) return;
            checking = true;
            try
            {
                string stopAt = mode.SelectedIndex switch
                {
                    0 => $"{Number(minutes)} minutes",
                    1 => $"Until {until.Text} local time",
                    _ => "Until stopped or the toolbox closes"
                };
                if (action == "start" && !await ConfirmAsync("Prevent idle sleep?",
                    $"{stopAt}\n{Picked(guard)}{(guard.SelectedIndex == 1 ? $" · {Number(reserve)}%" : "")}\n{Picked(process)}\n" +
                    $"{(screen.IsChecked == true ? "Keep display on" : "Normal display timeout")}\n\nThis can increase battery use. Windows settings are not changed.",
                    "Start hold")) return;
                if ((action == "extend" || action == "screen" && !displayHeld) &&
                    !await ConfirmAsync("Increase the current hold?", action == "extend" ? "Add 15 minutes." : "Keep the display awake too.", "Confirm")) return;
                var data = await CallAsync(new
                {
                    op = "awake." + action, mode = Picked(mode), minutes = minutes.Value.ToString(System.Globalization.CultureInfo.InvariantCulture),
                    until = until.Text, screen = action == "screen" ? !displayHeld : screen.IsChecked == true,
                    guard = Picked(guard), reserve = guard.SelectedIndex == 1 ? Number(reserve) : 0, generation,
                    process = process.SelectedIndex > 0 ? process.SelectedIndex - 1 : (int?)null,
                    confirmed = action != "status"
                });
                bool wasActive = active;
                active = data.GetProperty("active").GetBoolean();
                start.Visibility = settings.Visibility = ShowIf(!active);
                controls.Visibility = ShowIf(active);
                if (active)
                {
                    timer.Start();
                    displayHeld = data.GetProperty("screen").GetBoolean();
                    message.Text = displayHeld ? "System and display awake" : "System awake";
                    display.Content = displayHeld ? "Release display" : "Keep display on";
                    extend.IsEnabled = data.GetProperty("extend").GetBoolean();
                    var remaining = data.GetProperty("remaining");
                    string left = remaining.ValueKind == System.Text.Json.JsonValueKind.Number ? $"{Interval(remaining.GetInt64())} left" : "Manual stop";
                    elapsed.Text = $"{Interval(data.GetProperty("elapsed").GetInt64())} elapsed   ·   {left}   {data.GetProperty("process")}";
                }
                else
                {
                    timer.Stop();
                    string reason = data.GetProperty("status").ToString();
                    if (wasActive)
                    {
                        history.Children.Insert(0, Caption($"{reason}   ·   {elapsed.Text}"));
                        if (history.Children.Count > 20) history.Children.RemoveAt(20);
                        Notify("Awake ended: " + reason);
                    }
                    message.Text = "No active request";
                    elapsed.Text = reason;
                }
            }
            finally { checking = false; }
        }
        stop.Click += async (_, _) => await GuardAsync(() => Power("stop"));
        extend.Click += async (_, _) => await GuardAsync(() => Power("extend"));
        display.Click += async (_, _) => await GuardAsync(() => Power("screen"));
        start.Click += async (_, _) => await GuardAsync(() => Power("start"));
        timer.Tick += async (_, _) => await GuardAsync(() => Power("status"));
        liveChecks.Add(() => active || checking);
        cleanup.Add(timer.Stop);
        return Scroll(Card(Stack(message, elapsed, controls)),
            Card(Stack(settings, start)), Caption("The hold ends on exit, at the deadline or when an enabled guard triggers."), history);
    }
}
