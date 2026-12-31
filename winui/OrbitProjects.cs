using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed partial class QuickPanel
    {
        private sealed record Workspace(string Name, int Count, string[] Apps);
        private sealed record AppGroup(string Key, string Name);
        private sealed record Bounds(int X, int Y, int Width, int Height);
        private sealed record Candidate(int Id, string Title, uint Pid, string Screen, bool Minimized, bool Exact)
        {
            public string Description => $"#{Id + 1}   {Title}   ·   PID {Pid}   ·   {Screen}{(Minimized ? "   ·   Minimized" : "")}";
        }

        private sealed record SlotInfo(int Slot, string Title, string App, string Image, string Screen, Bounds Bounds,
            string State, string? Group, string? Original, bool Fallback, bool Missing, string? Blocked,
            Candidate[]? Choices, int? Suggested)
        {
            public string Geometry => $"{Screen}   ·   {Bounds.Width} × {Bounds.Height} at {Bounds.X}, {Bounds.Y}   ·   {State}";
            public string Description => $"{App}   ·   {Title}\n{Image}\n{Geometry}";
        }

        private Workspace[] projects = [];
        private Dictionary<string, string> groups = new(StringComparer.OrdinalIgnoreCase);
        private ulong revision;
        private bool loaded;

        private void ForgetProjects()
        {
            projects = [];
            groups.Clear();
            loaded = false;
        }

        private void UpdateProjects(JsonElement data)
        {
            revision = data.GetProperty("revision").GetUInt64();
            projects = Read<Workspace[]>(data.GetProperty("projects"));
            groups = Read<AppGroup[]>(data.GetProperty("groups")).ToDictionary(g => g.Key, g => g.Name, StringComparer.OrdinalIgnoreCase);
            loaded = true;
            Render();
        }

        private async Task LoadProjects()
        {
            UpdateProjects(await Call(new { op = "orbit.projects", requested = true }));
        }

        private void ShowProjects(Func<string, bool> match)
        {
            foreach (var item in projects)
            {
                string names = string.Join(", ", item.Apps);
                if (!match($"{item.Name} {names}")) continue;
                results.Children.Add(Card(Stack(Heading($"{item.Name}   ·   Workspace"),
                    Body($"{item.Count} saved windows   ·   {names}"),
                    Bar(Command("Review restore…", () => Review(item)), Command("Remove…", async () =>
                    {
                        if (!await Confirm("Remove saved workspace?", $"{item.Name}\nOnly the saved layout will be removed. Apps, groups and open windows won't change.", "Remove")) return;
                        UpdateProjects(await Call(new { op = "orbit.removeProject", revision, name = item.Name, requested = true, confirmed = true }));
                    })))));
            }
            var matches = groups.Where(g => match($"{g.Key} {g.Value}")).OrderBy(g => g.Value).ToArray();
            if (matches.Length == 0) return;
            var content = Stack();
            foreach (var (key, label) in matches)
                content.Children.Add(Row(new FontIcon { Glyph = "\uE8FD" }, Body($"{label}\n{key}"), Command("Edit…", () => Group(key))));
            results.Children.Add(new Expander
            {
                Header = $"Saved app groups   ·   {matches.Length} applications",
                HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch,
                IsExpanded = query.Text.Trim().Length != 0, Content = content
            });
        }

        private async Task Group(string key)
        {
            if (!loaded) await LoadProjects();
            var name = LineField("App group", groups.GetValueOrDefault(key, ""), 48);
            if (!await host.ReviewDialogAsync("Group this application?",
                Stack(Body(key), name, Body("Save this app path and label for workspace selection and search. Clear the label to ungroup it.")), "Save")) return;
            UpdateProjects(await Call(new { op = "orbit.group", key, name = name.Text, revision, requested = true, confirmed = true }));
        }

        private async Task CancelProject()
        {
            try { UpdateProjects(await Call(new { op = "orbit.cancelProject", revision, requested = true })); }
            catch (PreviewException) { ForgetProjects(); throw; }
            finally { Back(); }
        }

        private async Task Capture()
        {
            if (!await Confirm("Capture this desktop layout?",
                "Read your workspace library, display geometry and this desktop’s app paths, window titles, positions and states once. No screenshots are taken. Select the windows to save afterward.", "Capture")) return;
            if (!loaded) await LoadProjects();
            var data = await Call(new { op = "orbit.capture", revision, host = Environment.ProcessId, requested = true, confirmed = true });
            revision = data.GetProperty("revision").GetUInt64();
            var slots = Read<SlotInfo[]>(data.GetProperty("slots"));
            var skipped = Strings(data.GetProperty("skipped"));
            var name = LineField("Workspace name", limit: 48);
            var count = Caption("");
            var choices = Stack();
            var boxes = new List<(SlotInfo Item, CheckBox Box)>();
            void Count() => count.Text = $"{boxes.Count(pair => pair.Box.IsChecked == true)} selected   ·   64 maximum";
            foreach (var item in slots)
            {
                var box = new CheckBox { Content = Body($"{item.App}   ·   {item.Title}") };
                box.Checked += (_, _) => Count();
                box.Unchecked += (_, _) => Count();
                boxes.Add((item, box));
                choices.Children.Add(Card(Stack(box, Body(item.Image), Caption(item.Geometry))));
            }
            Count();
            if (slots.Length == 0) choices.Children.Add(Body("No eligible windows. Open a desktop app and capture again."));
            if (skipped.Length != 0) choices.Children.Add(new Expander
            {
                Header = $"{skipped.Length} unavailable windows", Content = Body(string.Join("\n", skipped)),
                HorizontalAlignment = HorizontalAlignment.Stretch
            });
            void Check(Func<SlotInfo, bool> select)
            {
                foreach (var (slot, box) in boxes) box.IsChecked = select(slot);
            }
            var filters = Stack(Bar(LocalButton("Select all", () => Check(_ => true)), LocalButton("Clear", () => Check(_ => false)), count));
            var labels = slots.Select(s => s.Group).OfType<string>().Distinct().Order().ToArray();
            if (labels.Length != 0)
            {
                var group = Choice("Saved app group", labels);
                filters.Children.Add(Columns(group, LocalButton("Select this group", () =>
                {
                    string value = Picked(group);
                    Check(slot => slot.Group == value);
                    if (string.IsNullOrWhiteSpace(name.Text)) name.Text = value;
                })));
            }
            var save = Command("Save workspace…", async () =>
            {
                var selected = boxes.Where(pair => pair.Box.IsChecked == true).Select(pair => pair.Item).ToArray();
                if (selected.Length is < 1 or > 64) throw new InvalidOperationException("Select 1–64 windows.");
                string label = name.Text.Trim();
                if (label.Length == 0) throw new InvalidOperationException("Name this workspace.");
                bool replace = projects.Any(p => p.Name == label);
                string review = string.Join("\n\n", selected.Select(s => s.Description));
                if (!await Confirm(replace ? "Replace this saved workspace?" : "Save this workspace?",
                    $"{label}\n\nThese {selected.Length} window records will be protected for this Windows account. Launch approvals are never saved.\n\n{review}",
                    replace ? "Replace" : "Save")) return;
                UpdateProjects(await Call(new { op = "orbit.saveProject", revision, name = label, replace,
                    ids = selected.Select(s => s.Slot).ToArray(), requested = true, confirmed = true }));
                query.Text = "";
                Back();
                host.Notify("Workspace saved. No windows were moved.", InfoBarSeverity.Success);
            }, true);
            Show(Stack(Heading("Choose windows to save"), name, filters, Bar(save, Command("Cancel", CancelProject)), choices));
        }

        private async Task Review(Workspace item, bool refresh = false)
        {
            string warning = refresh ? "Refresh discards current choices and launch approvals.\n\n" : "";
            if (!await Confirm("Review this workspace?",
                $"{item.Name}\n\n{warning}Check window titles, application paths, displays and running apps once. No windows will move and nothing will launch during review.", "Review")) return;
            var data = await Call(new { op = "orbit.review", name = item.Name, revision, host = Environment.ProcessId,
                requested = true, confirmed = true });
            revision = data.GetProperty("revision").GetUInt64();
            var slots = Read<SlotInfo[]>(data.GetProperty("rows"));
            var rows = Stack();
            var reuse = new List<(SlotInfo Slot, Candidate[] Options, ComboBox Box)>();
            var missing = new List<(SlotInfo Slot, Button Picker, TextBlock Status, CheckBox Check)>();
            var approved = new Dictionary<string, string>();
            var count = Caption("");
            void Count()
            {
                int moves = reuse.Count(r => r.Box.SelectedIndex > 0);
                int starts = missing.Where(r => r.Check.IsChecked == true).Select(r => r.Slot.Image).Distinct().Count();
                count.Text = $"{moves} windows to reuse   ·   {starts} applications to start once";
            }
            async Task ChooseApp(SlotInfo row)
            {
                bool revoke = approved.ContainsKey(row.Image);
                if (!revoke && !await Confirm("Choose this missing app?",
                    $"{row.Image}\n\nSelect this exact trusted desktop .exe. Quick launch will verify it and check for a running instance. You must still select the windows and confirm the restore.", "Choose .exe")) return;
                var result = await Call(new { op = revoke ? "orbit.revoke" : "orbit.approve", slot = row.Slot,
                    revision, owner = host.Hwnd.ToInt64(), requested = true, confirmed = true });
                if (result.ValueKind == JsonValueKind.Null) return;
                revision = result.GetProperty("revision").GetUInt64();
                string? path = result.GetProperty("path").GetString();
                if (path == null) approved.Remove(row.Image);
                else approved[row.Image] = path;
                foreach (var control in missing.Where(r => r.Slot.Image == row.Image))
                {
                    control.Check.IsChecked = false;
                    control.Check.IsEnabled = path != null;
                    control.Status.Text = path == null ? "Missing app. Skipped unless you choose it." : $"Approved for this restore only: {path}";
                    control.Picker.Content = path == null ? "Choose .exe…" : "Revoke approval";
                }
                Count();
            }
            foreach (var row in slots)
            {
                var panel = Stack(Heading($"{row.Slot + 1}.   {row.App}"), Body(row.Title), Body(row.Image), Caption(row.Geometry));
                if (row.Fallback) panel.Children.Add(Body($"{row.Original} is missing. The reviewed position uses {row.Screen} instead."));
                if (!string.IsNullOrEmpty(row.Blocked)) panel.Children.Add(Body(row.Blocked));
                else if (row.Missing)
                {
                    var picker = Command("Choose .exe…", () => ChooseApp(row));
                    var status = Body("Missing app. Skipped unless you choose it.");
                    var check = new CheckBox { Content = Body("Include this window after starting the app"), IsEnabled = false };
                    check.Checked += (_, _) => Count();
                    check.Unchecked += (_, _) => Count();
                    missing.Add((row, picker, status, check));
                    panel.Children.Add(Stack(status, picker, check));
                }
                else
                {
                    var options = row.Choices ?? [];
                    var names = options.Select(c => $"{(c.Id == row.Suggested ? "Suggested: " : "")}{c.Description}").Prepend("Skip this window").ToArray();
                    var box = Choice("Choose an open window on this desktop", names);
                    var message = Body("Skipped. A suggestion is not a selection.");
                    reuse.Add((row, options, box));
                    box.SelectionChanged += (_, _) =>
                    {
                        int index = box.SelectedIndex - 1;
                        message.Text = index < 0 ? "Skipped. A suggestion is not a selection." :
                            $"{options[index].Description}\n{(options[index].Exact ? "Title and window class match." : "Title or window class differs. Check your choice.")}";
                        Count();
                    };
                    panel.Children.Add(Stack(box, message));
                }
                rows.Children.Add(Card(panel));
            }
            Count();
            var restore = Command("Restore selected…", async () =>
            {
                var moves = reuse.Where(r => r.Box.SelectedIndex > 0)
                    .Select(r => new { slot = r.Slot.Slot, window = r.Options[r.Box.SelectedIndex - 1].Id }).ToArray();
                if (moves.Select(m => m.window).Distinct().Count() != moves.Length)
                    throw new InvalidOperationException("Choose each open window only once.");
                var opens = missing.Where(r => r.Check.IsChecked == true)
                    .Select(r => new { slot = r.Slot.Slot, path = approved[r.Slot.Image] }).ToArray();
                if (moves.Length + opens.Length == 0) throw new InvalidOperationException("Select at least one window.");
                var review = reuse.Where(r => r.Box.SelectedIndex > 0)
                    .Select(r => $"Move: {r.Options[r.Box.SelectedIndex - 1].Description}\n{r.Slot.Image}\n{r.Slot.Geometry}")
                    .Concat(missing.Where(r => r.Check.IsChecked == true)
                        .Select(r => $"Start once: {approved[r.Slot.Image]}\nMatch: {r.Slot.Title}\n{r.Slot.Geometry}"));
                if (!await Confirm("Restore these windows?",
                    $"{item.Name}\n{count.Text}\n\nRecheck the desktop and each approved app. A missing app starts at most once, with no arguments or documents. Unselected windows are skipped.\n\n{string.Join("\n\n", review)}",
                    opens.Length == 0 ? "Restore" : "Restore and launch")) return;
                windows = [];
                try
                {
                    var report = await Call(new { op = "orbit.restore", revision, moves, opens, requested = true, confirmed = true });
                    revision = report.GetProperty("revision").GetUInt64();
                    var summary = Stack(Heading(item.Name), Body($"Applications started: {report.GetProperty("started")}"),
                        LocalButton("Back to Quick launch", Back));
                    foreach (var result in report.GetProperty("rows").EnumerateArray())
                        summary.Children.Add(Card(Stack(Heading(result.GetProperty("state").ToString()),
                            Body(result.GetProperty("title").ToString()), Body(result.GetProperty("detail").ToString()))));
                    Show(summary, false);
                }
                catch (PreviewException)
                {
                    ForgetProjects();
                    Back();
                    throw;
                }
            }, true);
            Show(Stack(Heading($"Review: {item.Name}"),
                Body("Choose one open window per slot or skip it. For a missing app, choose the exact .exe and check each slot to include. Slots for the same app share one launch."),
                count, Bar(restore, Command("Refresh review…", () => Review(item, true)), Command("Cancel", CancelProject)), rows));
        }
    }
}
