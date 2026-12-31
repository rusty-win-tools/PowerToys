using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Windows.Foundation;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private FrameworkElement GesturePad()
    {
        var pad = new Canvas { Height = 225, Background = Tint };
        AutomationProperties.SetName(pad, "Draw a gesture using the left mouse button, a pen or touch.");
        var line = new Polyline { StrokeThickness = 4, Stroke = Accent, StrokeLineJoin = PenLineJoin.Round };
        pad.Children.Add(line);
        var name = LineField("Gesture name", limit: 48);
        var app = LineField("App name (blank for all)", limit: 255);
        var action = Choice("Binding");
        var enabled = new CheckBox { Content = "Enabled", IsChecked = true };
        var modifier = Choice("Modifier", "Control", "Shift", "Both");
        var button = Choice("Button", "Middle", "Right");
        var threshold = NumberField("Match (%)", 82, 75, 96);
        var thresholdPanel = Columns(modifier, button, threshold);
        var match = Body("The pad never sends a shortcut. Load your bindings to test a drawing.");
        var samples = Stack();
        var status = Body("Listening is off. Load or create a local gesture library to begin.");
        var liveStatus = Body("");
        var scopes = Body("");
        var library = Stack();
        var query = SearchBox("Filter names or apps");
        toolSearches["gesture"] = query;
        var points = new List<float[]>();
        var examples = new List<JsonElement>();
        var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(500) };
        JsonElement[] bindings = [], actions = [];
        ulong? revision = null;
        uint? pointer = null;
        int? index = null;
        bool active = false, busy = false, filling = false, dirty = false, configuring = false;
        string trigger = "";

        void ClearPad()
        {
            pointer = null;
            pad.ReleasePointerCaptures();
            points.Clear();
            line.Points.Clear();
            match.Text = "Draw one stroke at least 24 pixels across.";
        }
        void Push(PointerRoutedEventArgs e)
        {
            Point point = e.GetCurrentPoint(pad).Position;
            if (point.X < 0 || point.X >= pad.ActualWidth || point.Y < 0 || point.Y >= pad.Height)
            {
                ClearPad();
                match.Text = "Drawing canceled. Keep the stroke inside the pad.";
                return;
            }
            if (points.Count >= 2048)
            {
                ClearPad();
                match.Text = "Use a shorter stroke.";
                return;
            }
            points.Add([(float)point.X, (float)point.Y]);
            line.Points.Add(point);
            e.Handled = true;
        }
        pad.PointerPressed += (_, e) =>
        {
            if (pointer != null || busy || !e.GetCurrentPoint(pad).Properties.IsLeftButtonPressed) return;
            ClearPad();
            if (!pad.CapturePointer(e.Pointer)) return;
            pointer = e.Pointer.PointerId;
            Push(e);
        };
        pad.PointerMoved += (_, e) => { if (e.Pointer.PointerId == pointer) Push(e); };
        pad.PointerReleased += (_, e) =>
        {
            if (e.Pointer.PointerId != pointer) return;
            Push(e);
            pointer = null;
            pad.ReleasePointerCapture(e.Pointer);
        };
        pad.PointerCaptureLost += (_, e) => { if (e.Pointer.PointerId == pointer) ClearPad(); };
        void ShowExamples()
        {
            samples.Children.Clear();
            for (int i = 0; i < examples.Count; i++)
            {
                int selected = i;
                var view = new Canvas { Height = 64, Width = 64, Background = Tint };
                var sample = new Polyline { StrokeThickness = 2, Stroke = Accent };
                foreach (var point in examples[i].EnumerateArray())
                    sample.Points.Add(new Point(32 + point[0].GetDouble() * 54, 32 + point[1].GetDouble() * 54));
                view.Children.Add(sample);
                var remove = LocalButton("Remove example", () =>
                {
                    examples.RemoveAt(selected);
                    dirty = true;
                    ShowExamples();
                });
                samples.Children.Add(Row(view, Label($"Example {i + 1} of 6"), remove));
            }
            if (examples.Count == 0) samples.Children.Add(Body("Add up to six example strokes to this binding."));
        }
        void Edit(int? selected)
        {
            filling = true;
            try
            {
                index = selected;
                JsonElement? item = selected.HasValue ? bindings[selected.Value] : null;
                name.Text = item?.GetProperty("name").ToString() ?? "";
                app.Text = item?.GetProperty("app").ToString() ?? "";
                enabled.IsChecked = item?.GetProperty("enabled").GetBoolean() ?? true;
                string command = item?.GetProperty("action").ToString() ?? "Preview";
                action.SelectedIndex = Array.FindIndex(actions, a => a.GetProperty("id").ToString() == command);
                examples.Clear();
                if (item.HasValue) examples.AddRange(item.Value.GetProperty("samples").EnumerateArray());
                ShowExamples();
                ClearPad();
                dirty = false;
            }
            finally { filling = false; }
        }
        async Task<bool> Discard() => !dirty || await ConfirmAsync("Discard unsaved gesture?", "Your edits and unsaved examples will be lost.", "Discard");
        string Describe(JsonElement item)
        {
            var id = item.GetProperty("action").ToString();
            var label = actions.First(a => a.GetProperty("id").ToString() == id).GetProperty("label").ToString();
            var scope = item.GetProperty("app").ToString();
            return $"{item.GetProperty("name")}   ·   {(scope.Length == 0 ? "All apps" : scope)}   ·   {label}";
        }
        void ShowBindings()
        {
            library.Children.Clear();
            foreach (var (item, i) in bindings.Select((value, i) => (value, i)))
            {
                string label = Describe(item);
                if (!label.Contains(query.Text.Trim(), StringComparison.CurrentCultureIgnoreCase)) continue;
                var edit = ActionButton("Edit", async () =>
                {
                    if (!busy && await Discard()) Edit(i);
                });
                var remove = ActionButton("Remove…", () => Run(async () =>
                {
                    if (!await Discard() || !await ConfirmAsync("Remove gesture?", label, "Remove")) return;
                    ShowState(await CallAsync(new { op = "gesture.remove", revision, index = i, confirmed = true }));
                }));
                string summary = $"{item.GetProperty("samples").GetArrayLength()} examples   ·   {(item.GetProperty("enabled").GetBoolean() ? "Enabled" : "Disabled")}";
                library.Children.Add(Card(Stack(Body(label), Caption(summary), Bar(edit, remove))));
            }
            if (library.Children.Count == 0) library.Children.Add(Body("No matching bindings."));
        }
        void ShowState(JsonElement data)
        {
            filling = true;
            var prefs = data.GetProperty("settings");
            revision = data.GetProperty("revision").GetUInt64();
            bindings = prefs.GetProperty("bindings").EnumerateArray().ToArray();
            actions = data.GetProperty("actions").EnumerateArray().ToArray();
            action.ItemsSource = actions.Select(a => a.GetProperty("label").ToString()).ToArray();
            modifier.SelectedItem = prefs.GetProperty("trigger").GetProperty("modifier").ToString();
            button.SelectedItem = prefs.GetProperty("trigger").GetProperty("button").ToString();
            threshold.Value = prefs.GetProperty("threshold").GetInt32();
            trigger = $"{(modifier.SelectedIndex == 2 ? "Ctrl + Shift" : Picked(modifier))} + {Picked(button)}";
            status.Text = $"{bindings.Length} bindings   ·   {trigger}   ·   {threshold.Value}% threshold";
            scopes.Text = $"Recognize any app or specify an executable name. Shortcuts are limited to: {string.Join(", ", Strings(data.GetProperty("apps")))}.";
            configuring = false;
            Edit(null);
            ShowBindings();
        }
        var editPanel = Stack(Columns(name, app), Columns(action, enabled), scopes, samples);
        async Task Run(Func<Task> work)
        {
            if (busy) return;
            busy = true;
            editPanel.IsHitTestVisible = thresholdPanel.IsHitTestVisible = false;
            try { await WhileBusyAsync(work); }
            finally { busy = false; editPanel.IsHitTestVisible = thresholdPanel.IsHitTestVisible = true; }
        }
        void Ready()
        {
            if (revision == null) throw new InvalidOperationException("Load the gesture library first.");
        }
        var load = ActionButton("Load bindings", () => Run(async () =>
        {
            if (await Discard()) ShowState(await CallAsync(new { op = "gesture.load", requested = true }));
        }), true);
        var sample = ActionButton("Add example", () => Run(async () =>
        {
            Ready();
            if (examples.Count == 6) throw new InvalidOperationException("Remove an example before adding another.");
            examples.Add(await CallAsync(new { op = "gesture.sample", points }));
            dirty = true;
            ShowExamples();
            ClearPad();
        }));
        var test = ActionButton("Test drawing", () => Run(async () =>
        {
            Ready();
            var result = await CallAsync(new { op = "gesture.match", points, revision, app = app.Text.Trim() });
            string? suggested = result.GetProperty("action").GetString();
            match.Text = result.GetProperty("match").ToString() + (suggested == null ? "" : $"   ·   Would run {suggested}") + "   ·   Nothing sent";
        }));
        var save = ActionButton("Review binding…", () => Run(async () =>
        {
            Ready();
            var command = actions[action.SelectedIndex].GetProperty("id").ToString();
            object Request(string op) => new
            {
                op, index, revision, name = name.Text, app = app.Text, enabled = enabled.IsChecked == true,
                action = command, samples = examples, confirmed = op == "gesture.save"
            };
            string[] warnings = Strings(await CallAsync(Request("gesture.review")));
            var body = Body($"{name.Text.Trim()}   ·   {(app.Text.Trim().Length == 0 ? "All apps" : app.Text.Trim())}\n{Picked(action)}   ·   {examples.Count} examples\n\n{string.Join("\n", warnings.Take(12))}\nSaving never starts the listener.");
            if (await ReviewDialogAsync("Save this binding locally?", new ScrollViewer { Content = body, MaxHeight = 280 }, "Save"))
                ShowState(await CallAsync(Request("gesture.save")));
        }), true);
        var configure = ActionButton("Save trigger", () => Run(async () =>
        {
            Ready();
            if (dirty) throw new InvalidOperationException("Save or discard the current binding first.");
            ShowState(await CallAsync(new
            {
                op = "gesture.configure", revision, threshold = Number(threshold),
                trigger = new { modifier = Picked(modifier), button = Picked(button) }, confirmed = true
            }));
        }));
        void Monitor(JsonElement data)
        {
            active = data.GetProperty("active").GetBoolean();
            if (active) timer.Start(); else timer.Stop();
            if (data.GetProperty("message").GetString() is string message) liveStatus.Text = message;
            else if (!active) liveStatus.Text = "Listening is off.";
        }
        async Task Start(bool armed)
        {
            Ready();
            if (dirty || configuring) throw new InvalidOperationException("Save or discard your changes before listening.");
            var detail = Editor("Enabled bindings", "", true);
            detail.Height = 145;
            detail.Text = string.Join("\r\n", bindings.Where(b => b.GetProperty("enabled").GetBoolean()).Select(Describe));
            var consent = Body($"While this toolbox is open, listen across desktop apps for {trigger}. That button press is consumed. The stroke and app name are used only for recognition. Stop here or close the toolbox.\n\n" +
                (armed ? "A clear match in a listed supported app can send its Find or Zoom shortcut. Use only with trusted apps." : "Preview only. No shortcuts will be sent."));
            if (!await ReviewDialogAsync(armed ? "Enable gesture actions?" : "Start recognition only?", Stack(consent, detail), armed ? "Enable actions" : "Listen")) return;
            Monitor(await CallAsync(new { op = "gesture.start", revision, armed, allow_shortcuts = armed, requested = true, confirmed = true }));
        }
        var stop = ActionButton("Stop listening", async () =>
        {
            Monitor(await CallAsync(new { op = "gesture.stop" }));
        });
        timer.Tick += async (_, _) =>
        {
            if (busy || !active || hostCheckingClose) return;
            await GuardAsync(() => Run(async () => Monitor(await CallAsync(new { op = "gesture.status" }))));
        };
        query.TextChanged += (_, _) => ShowBindings();
        foreach (var field in new[] { name, app }) field.TextChanging += (_, _) => { if (!filling) dirty = true; };
        enabled.Click += (_, _) => dirty = true;
        action.SelectionChanged += (_, _) => { if (!filling) dirty = true; };
        foreach (var field in new[] { modifier, button }) field.SelectionChanged += (_, _) => { if (!filling) configuring = true; };
        threshold.ValueChanged += (_, _) => { if (!filling) configuring = true; };
        unsavedChecks.Add(() => dirty || configuring);
        liveChecks.Add(() => active);
        cleanup.Add(timer.Stop);
        var add = ActionButton("New binding", async () => { if (!busy && await Discard()) Edit(null); });
        return Scroll(Bar(load, add, stop), status, liveStatus, Card(Stack(pad, match, Bar(sample, test, LocalButton("Clear pad", ClearPad)))),
            Card(Stack(editPanel, save)), Heading("Saved gestures"), query, library,
            Card(Stack(Heading("Desktop recognition"), thresholdPanel, configure,
                Bar(ActionButton("Listen in preview…", () => Run(() => Start(false))),
                    ActionButton("Enable actions…", () => Run(() => Start(true)))))));
    }
}
