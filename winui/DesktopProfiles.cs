using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private static string[] Strings(JsonElement array) => array.EnumerateArray().Select(item => item.ToString()).ToArray();

    private FrameworkElement DeskProfiles()
    {
        var profileName = LineField("Profile name", limit: 48);
        var saved = Choice("Saved desks");
        var fallback = Choice("If a display is missing", "Skip its windows");
        var live = Editor("Current desk", "Inspect once to list displays, windows, devices and audio endpoints.", true);
        var before = Editor("Saved desk", "Compare a profile or your last restore point.", true);
        var changes = Stack();
        var notes = Body("Nothing is monitored. A comparison never moves windows or changes volume.");
        var selections = new List<(CheckBox Box, string Change)>();
        ulong? ticket = null;
        int version = 0;
        bool busy = false;

        void Reset()
        {
            ++version;
            selections.Clear();
            changes.Children.Clear();
            before.Text = "";
        }
        void List(JsonElement names, string? prefer = null)
        {
            string[] options = Strings(names);
            saved.ItemsSource = options;
            saved.SelectedIndex = options.Length == 0 ? -1 : Math.Max(0, Array.IndexOf(options, prefer));
            if (options.Length == 0) notes.Text = "No desks saved. Inspect the current desk and give it a name.";
            Reset();
        }
        async Task Run(Func<Task> action)
        {
            if (busy) return;
            busy = true;
            try { await WhileBusyAsync(action); }
            finally { busy = false; }
        }
        var inspect = ActionButton("Inspect desk…", () => Run(async () =>
        {
            if (!await ConfirmAsync("Read your desktop once?",
                "List display geometry, window titles and positions, app identities, audio settings and attached devices. Nothing is saved until you choose Save desk.", "Inspect")) return;
            var reply = await CallAsync(new { op = "dock.scan", requested = true, host = Environment.ProcessId });
            Reset();
            ticket = reply.GetProperty("ticket").GetUInt64();
            live.Text = reply.GetProperty("info").ToString();
            fallback.ItemsSource = Strings(reply.GetProperty("displays")).Prepend("Skip its windows").ToArray();
            fallback.SelectedIndex = 0;
            string[] warnings = Strings(reply.GetProperty("warnings"));
            notes.Text = warnings.Length == 0 ? "Desk inspected. Compare it or save this snapshot." : string.Join("\n", warnings);
        }), true);
        var clear = ActionButton("Clear details", () => Run(async () =>
        {
            await CallAsync(new { op = "dock.clear" });
            Reset();
            ticket = null;
            live.Text = "";
            fallback.ItemsSource = new[] { "Skip its windows" };
            fallback.SelectedIndex = 0;
            notes.Text = "Details cleared from memory. Saved profiles are unchanged.";
        }));
        var save = ActionButton("Save desk…", () => Run(async () =>
        {
            if (!ticket.HasValue) throw new InvalidOperationException("Inspect the desk first.");
            string name = profileName.Text.Trim();
            if (!await ConfirmAsync($"Save desk “{name}”?", "The details in Current desk, including window titles and device identifiers, will be protected for this Windows account.", "Save")) return;
            List(await CallAsync(new { op = "dock.save", name, ticket, requested = true, confirmed = true }), name);
            profileName.Text = "";
            notes.Text = "Saved the inspected desk.";
        }));
        var remove = ActionButton("Delete…", () => Run(async () =>
        {
            string name = Picked(saved);
            if (await ConfirmAsync("Delete saved desk?", $"{name}\nNo windows, devices or Windows settings will change.", "Delete"))
                List(await CallAsync(new { op = "dock.remove", name, requested = true, confirmed = true }));
        }));
        async Task Compare(bool recovery)
        {
            if (!ticket.HasValue) throw new InvalidOperationException("Inspect the current desk first.");
            string name = recovery ? "Restore point" : Picked(saved);
            Reset();
            int request = version;
            var data = await CallAsync(new
            {
                op = "dock.compare", name, requested = true, recovery, ticket,
                fallback = fallback.SelectedIndex > 0 ? (int?)(fallback.SelectedIndex - 1) : null
            });
            ticket = data.GetProperty("ticket").GetUInt64();
            if (request != version) return;
            before.Text = data.GetProperty("saved").ToString();
            notes.Text = $"{name}   ·   {data.GetProperty("presence")}";
            foreach (var row in data.GetProperty("rows").EnumerateArray())
            {
                string title = row.GetProperty("label").ToString();
                string detail = row.GetProperty("detail").ToString();
                var box = new CheckBox { Content = Body(title), IsEnabled = row.GetProperty("enabled").GetBoolean() };
                selections.Add((box, $"{title}\n{detail}"));
                changes.Children.Add(Card(Stack(box, Body(detail))));
            }
            if (selections.Count == 0) changes.Children.Add(Body("No differences to display."));
        }
        var apply = ActionButton("Apply checked changes…", () => Run(async () =>
        {
            int[] selected = Enumerable.Range(0, selections.Count).Where(i => selections[i].Box.IsChecked == true).ToArray();
            if (selected.Length == 0) throw new InvalidOperationException("Check one or more available changes after comparing.");
            var details = Editor("Changes", "", true);
            details.Text = string.Join("\n\n", selected.Select(i => selections[i].Change));
            if (!await ReviewDialogAsync("Restore selected settings?", Stack(details,
                Body("Windows and audio will be checked again. A local restore point replaces the previous one. Check output volume before playing audio.")), "Apply checked")) return;
            try
            {
                var data = await CallAsync(new { op = "dock.apply", selected, ticket, confirmed = true });
                live.Text = data.GetProperty("info").ToString();
                notes.Text = string.Join("\n", Strings(data.GetProperty("messages")));
                ticket = live.Text.Length == 0 ? null : data.GetProperty("ticket").GetUInt64();
            }
            catch
            {
                ticket = null;
                notes.Text = "Inspect the desk again before continuing.";
                throw;
            }
            finally { Reset(); }
        }));
        saved.SelectionChanged += (_, _) => Reset();
        fallback.SelectionChanged += (_, _) => Reset();
        var load = ActionButton("Load desks", () => Run(async () => List(await CallAsync(new { op = "dock.list", requested = true }))));
        return Scroll(Bar(inspect, clear, load), notes, Card(Stack(Columns(live, before), profileName, save)),
            Card(Stack(Columns(saved, fallback), Bar(ActionButton("Compare", () => Run(() => Compare(false)), true),
                ActionButton("Compare restore point", () => Run(() => Compare(true))), remove))), changes, apply);
    }

    private FrameworkElement Appearance()
    {
        var name = LineField("Scene name", limit: 48);
        var style = Choice("Fit", "Fill", "Fit", "Center", "Stretch");
        var red = NumberField("Red", 30, 0, 255);
        var green = NumberField("Green", 42, 0, 255);
        var blue = NumberField("Blue", 57, 0, 255);
        var schedule = new CheckBox { Content = "Include in the manual-start schedule" };
        var start = LineField("From (HH:MM)", "08:00", 5);
        var end = LineField("Until (HH:MM)", "18:00", 5);
        var power = Choice("Power", "Any", "Plugged", "Battery");
        var setup = Choice("Displays", "Any", "Single", "Multiple");
        var days = new[] { "Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun" }.Select(day =>
            new CheckBox { Content = day, IsChecked = true, MinWidth = 0 }).ToArray();
        var rule = Stack(Columns(start, end), Columns(power, setup), Bar(days[..4]), Bar(days[4..]));
        rule.Visibility = Visibility.Collapsed;
        var preview = new Image { Height = 218 };
        var previewFrame = new Border { Child = preview, CornerRadius = new(6) };
        var draftDetails = Body("Choose a picture, name your scene and preview it before saving.");
        var display = Choice("Display for a picture override");
        var current = Editor("Current wallpaper", "Inspect to map displays or check current settings.", true);
        current.Height = 122;
        var saved = Choice("Saved scenes");
        var ruleLabel = Body("");
        var status = Body("The scheduler starts off. Changes require a separate review.");
        var timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(15) };
        string[] rules = [];
        ulong? revision = null;
        bool busy = false, running = false, dirty = false;
        int version = 0;

        void Changed()
        {
            ++version;
            dirty = true;
            if (!revision.HasValue) return;
            revision = null;
            preview.Source = null;
            draftDetails.Text = "Draft changed. Preview again before saving. Add any picture overrides after previewing.";
        }
        void ShowList(JsonElement data, string? prefer = null)
        {
            var entries = data.EnumerateArray().ToArray();
            string[] names = entries.Select(item => item.GetProperty("name").ToString()).ToArray();
            rules = entries.Select(item => item.GetProperty("rule").ToString()).ToArray();
            saved.ItemsSource = names;
            saved.SelectedIndex = names.Length == 0 ? -1 : Math.Max(0, Array.IndexOf(names, prefer));
            ruleLabel.Text = names.Length == 0 ? "No saved scenes." : rules[saved.SelectedIndex];
        }
        async Task Run(Func<Task> action)
        {
            if (busy) return;
            busy = true;
            try { await WhileBusyAsync(action); }
            finally { busy = false; }
        }
        async Task Preview()
        {
            int request = version;
            int[] color = [Number(red), Number(green), Number(blue)];
            var result = await CallAsync(new
            {
                op = "scene.preview", requested = true, name = name.Text, paths = Selection("scenes").Paths, style = Picked(style),
                color, enabled = schedule.IsChecked == true, days = days.Select(check => check.IsChecked == true).ToArray(),
                start = start.Text, end = end.Text, power = power.SelectedIndex == 0 ? null : Picked(power), setup = Picked(setup)
            });
            var bitmap = await BitmapAsync(result.GetProperty("png").ToString());
            if (request != version) return;
            previewFrame.Background = new SolidColorBrush(Windows.UI.Color.FromArgb(255, (byte)color[0], (byte)color[1], (byte)color[2]));
            preview.Stretch = style.SelectedIndex switch { 0 => Stretch.UniformToFill, 1 => Stretch.Uniform, 2 => Stretch.None, _ => Stretch.Fill };
            preview.Source = bitmap;
            revision = result.GetProperty("revision").GetUInt64();
            draftDetails.Text = $"{name.Text}   ·   {string.Join(" × ", Coordinates(result.GetProperty("size")))}   ·   {Picked(style)}   ·   Approximate preview";
            dirty = true;
        }
        var inspect = ActionButton("Inspect wallpaper…", () => Run(async () =>
        {
            if (!await ConfirmAsync("Inspect current wallpaper?", "Read display layout, picture paths, fit, desktop color and power state once.", "Inspect")) return;
            var result = await CallAsync(new { op = "scene.status", requested = true });
            current.Text = result.GetProperty("detail").ToString();
            display.ItemsSource = Strings(result.GetProperty("screens"));
            display.SelectedIndex = 0;
            if (result.GetProperty("blocked").GetString() is string why) status.Text = why;
        }));
        var customize = ActionButton("Override picture…", () => Run(async () =>
        {
            if (revision == null || display.SelectedIndex < 0) throw new InvalidOperationException("Preview a draft, inspect the displays and choose one first.");
            int request = version;
            string? path = await OpenFileAsync(".jpg", ".jpeg", ".png", ".bmp");
            if (path == null || request != version) return;
            var result = await CallAsync(new { op = "scene.override", requested = true, revision, index = display.SelectedIndex, paths = new[] { path } });
            if (request != version) return;
            revision = result.GetProperty("revision").GetUInt64();
            draftDetails.Text = result.GetProperty("detail").ToString();
        }));
        var save = ActionButton("Save scene…", () => Run(async () =>
        {
            if (revision == null) throw new InvalidOperationException("Preview the current draft first.");
            string title = name.Text.Trim();
            if (!await ConfirmAsync($"Save scene “{title}”?", "Saves the rule and picture references protected for this Windows account. Nothing will be applied.", "Save")) return;
            int request = version;
            ShowList(await CallAsync(new { op = "scene.save", revision, requested = true, confirmed = true }), title);
            if (request != version) return;
            revision = null;
            dirty = false;
            draftDetails.Text = "Scene saved. Select it below to review changes.";
        }));
        var remove = ActionButton("Delete scene…", () => Run(async () =>
        {
            string title = Picked(saved);
            if (await ConfirmAsync("Delete scene?", $"{title}\nYour pictures and current wallpaper stay unchanged.", "Delete"))
                ShowList(await CallAsync(new { op = "scene.remove", name = title, requested = true, confirmed = true }));
        }));
        var stop = ActionButton("Stop schedule", () => Run(async () =>
        {
            await CallAsync(new { op = "scene.stop" });
            timer.Stop();
            running = false;
            status.Text = "Schedule stopped. Review the restore point to revert wallpaper changes.";
        }));
        async Task Apply(string mode)
        {
            string title = mode == "Manual" ? Picked(saved) : mode;
            var plan = await CallAsync(new { op = "scene.prepare", mode, name = title, requested = true });
            var detail = Editor("Current and proposed settings", "", true);
            detail.Text = $"{plan.GetProperty("current")}\r\n\r\n→ {title}\r\n{plan.GetProperty("detail")}";
            string consent = mode switch
            {
                "Schedule" => "Check wallpaper, display layout, time and power every 15 seconds while open. Apply the first matching rule in name order. The first change backs up your current pictures in this profile. Stop does not revert changes.",
                "Restore" => "Restore the local backup. This changes wallpaper, fit and desktop background color.",
                _ => "Back up the current desktop pictures in this profile, replacing the previous restore point. Apply wallpaper, fit and desktop color."
            };
            if (!await ReviewDialogAsync(mode == "Schedule" ? "Start wallpaper schedule?" : "Change wallpaper?", Stack(detail, Body(consent)), mode == "Schedule" ? "Start" : "Apply"))
            {
                await CallAsync(new { op = "scene.cancel" });
                return;
            }
            var result = await CallAsync(new { op = "scene.apply", ticket = plan.GetProperty("ticket"), confirmed = true });
            running = result.GetProperty("running").GetBoolean();
            status.Text = (running ? "Schedule on. " : "Wallpaper updated. ") + result.GetProperty("message");
            if (running) timer.Start();
            current.Text = "";
            display.ItemsSource = Array.Empty<string>();
        }
        timer.Tick += async (_, _) =>
        {
            if (hostDialog || hostCheckingClose || !running) return;
            await GuardAsync(() => Run(async () =>
            {
                try
                {
                    var result = await CallAsync(new { op = "scene.tick" });
                    if (result.GetProperty("message").GetString() is string message) status.Text = $"Schedule on. {message}";
                }
                catch
                {
                    running = false;
                    timer.Stop();
                    status.Text = "Schedule stopped. Inspect settings, then review before restarting.";
                    throw;
                }
            }));
        };
        var clear = ActionButton("Clear draft", () => Run(async () =>
        {
            if (dirty && !await ConfirmAsync("Discard this draft?", "This removes the preview and overrides only. Saved scenes stay available.", "Discard")) return;
            await CallAsync(new { op = "scene.clear" });
            name.Text = current.Text = draftDetails.Text = "";
            display.ItemsSource = Array.Empty<string>();
            revision = null;
            preview.Source = null;
            dirty = false;
        }));
        saved.SelectionChanged += (_, _) => ruleLabel.Text = rules.ElementAtOrDefault(saved.SelectedIndex) ?? "";
        schedule.Click += (_, _) => { rule.Visibility = ShowIf(schedule.IsChecked == true); Changed(); };
        foreach (var day in days) day.Click += (_, _) => Changed();
        foreach (var text in new[] { start, end, name }) text.TextChanging += (_, _) => Changed();
        foreach (var option in new[] { style, setup, power }) option.SelectionChanged += (_, _) => Changed();
        foreach (var channel in new[] { red, green, blue }) channel.ValueChanged += (_, _) => Changed();
        unsavedChecks.Add(() => dirty);
        liveChecks.Add(() => running);
        cleanup.Add(timer.Stop);
        var load = ActionButton("Load scenes", () => Run(async () => ShowList(await CallAsync(new { op = "scene.list", requested = true }))));
        return Scroll(status, Bar(inspect, load, stop), Card(Stack(saved, ruleLabel, Bar(
            ActionButton("Review scene…", () => Run(() => Apply("Manual")), true),
            ActionButton("Review schedule…", () => Run(() => Apply("Schedule")))),
            Bar(ActionButton("Restore point…", () => Run(() => Apply("Restore"))), remove))),
            Heading("Create a scene"), InputPicker("scenes", "One local PNG, JPEG or BMP, at most 64 MiB.", Changed),
            Card(Stack(Columns(name, style), Heading("Background color"), Columns(red, green, blue), schedule, rule,
                Bar(ActionButton("Preview", () => Run(Preview), true), save, clear), previewFrame, draftDetails)),
            Card(Stack(current, display, customize)));
    }
}
