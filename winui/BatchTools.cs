using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record BatchRule(string Kind, string First, string Second, bool Enabled = true);

    private static string RuleDescription(BatchRule step) => step.Kind switch
    {
        "Affix" => $"{step.First} [name] {step.Second}",
        "Replace" or "Photo clock" => $"{step.First} → {step.Second}",
        "Number" or "Sequence" => $"start {step.First} · {step.Second} digits",
        "Fit" or "Stretch" => $"{step.First} × {step.Second} px",
        _ => step.First
    };

    private FrameworkElement BatchTool(string key)
    {
        bool copies = key == "images";
        var steps = new List<BatchRule>();
        string[] kinds = copies
            ? ["Fit", "Stretch", "Convert", "Affix", "Replace", "Number", "Subfolder"]
            : ["Affix", "Replace", "Number", "Sequence", "Uppercase", "Lowercase", "Extension", "Kind", "Month", "Subfolder", "Photo clock", "Fit", "Stretch", "Convert"];
        var kind = Choice("Rule", kinds);
        var first = LineField("Prefix");
        var second = LineField("Suffix");
        var type = Choice("Output format", "PNG", "JPEG", "WebP", "BMP");
        var help = Body("");
        var chain = Stack();
        var rows = Stack();
        var journal = Stack();
        var summary = Body("Add rules in order, then review every result.");
        int generation = 0;
        ulong? ticket = null;
        string pendingSummary = "";
        var commit = new Button { Content = copies ? "Create copies…" : "Apply reviewed changes…", IsEnabled = false };
        void InvalidateReview()
        {
            ++generation;
            rows.Children.Clear();
            commit.IsEnabled = false;
            ticket = null;
            summary.Text = "Preview again after changing the selection or rules.";
        }
        void Refresh()
        {
            InvalidateReview();
            chain.Children.Clear();
            foreach (var (step, index) in steps.Select((step, index) => (step, index)))
            {
                var on = new CheckBox { IsChecked = step.Enabled, Content = step.Kind };
                on.Click += (_, _) => { steps[index] = step with { Enabled = on.IsChecked == true }; Refresh(); };
                Button Move(int delta)
                {
                    var button = IconButton(delta < 0 ? "\uE74A" : "\uE74B", delta < 0 ? "Move rule up" : "Move rule down");
                    int next = index + delta;
                    button.IsEnabled = next >= 0 && next < steps.Count;
                    button.Click += (_, _) => { (steps[next], steps[index]) = (steps[index], steps[next]); Refresh(); };
                    return button;
                }
                var remove = IconButton("\uE74D", $"Remove {step.Kind}");
                remove.Click += (_, _) => { steps.RemoveAt(index); Refresh(); };
                chain.Children.Add(Row(on, Body(RuleDescription(step)), Bar(Move(-1), Move(1), remove)));
            }
        }
        void Options()
        {
            string current = Picked(kind);
            var (a, b, description) = current switch
            {
                "Affix" => ("Prefix", "Suffix", "Place text around the stem, keeping its extension."),
                "Replace" => ("Find", "Replace with", "Replace literal text in the stem."),
                "Number" or "Sequence" => ("Start", "Digits (1–9)", current == "Number" ? "Append a sequence number." : "Use only the sequence as the name."),
                "Photo clock" => ("Camera reading", "Correct time", "Enter both as YYYY-MM-DD HH:MM:SS. Writes corrected JPEG copies and skips unsupported photos."),
                "Fit" or "Stretch" => ("Width (px)", "Height (px)", current == "Fit" ? "Keep proportions. Do not enlarge." : "Resize to the exact dimensions."),
                "Subfolder" => ("Folder name", "", "Use a single folder name under the source folder."),
                "Extension" or "Kind" or "Month" => ("", "", "Group files into subfolders under each source folder."),
                "Convert" => ("", "", "Create new copies in the chosen format."),
                _ => ("", "", "Change the case of file names.")
            };
            first.Visibility = ShowIf(a != "");
            second.Visibility = ShowIf(b != "");
            type.Visibility = ShowIf(current == "Convert");
            first.Header = a;
            second.Header = b;
            help.Text = description;
            (first.Text, second.Text) = current switch
            {
                "Fit" or "Stretch" => ("1280", "720"),
                "Number" or "Sequence" => ("1", "3"),
                _ => ("", "")
            };
        }
        kind.SelectionChanged += (_, _) => { if (kind.SelectedIndex >= 0) Options(); };
        Options();
        var add = LocalButton("Add rule", () =>
        {
            if (steps.Count >= 32) { Notify("Use up to 32 rules."); return; }
            string selected = Picked(kind);
            steps.Add(new(selected, selected == "Convert" ? Picked(type) : first.Text, second.Text));
            Refresh();
        });
        Action? resetCopies = null;
        var picker = InputPicker(key, copies
            ? "Select up to 128 still PNG, JPEG, WebP, BMP, GIF or TIFF files."
            : "Select up to 128 local files.", () => { InvalidateReview(); resetCopies?.Invoke(); });
        async Task Preview()
        {
            var paths = Selection(key).Paths;
            InvalidateReview();
            int request = generation;
            var review = await CallAsync(new
            {
                op = "file.preview", paths, copies,
                rules = steps.Select(s => new { kind = s.Kind, first = s.First, second = s.Second, enabled = s.Enabled }).ToArray()
            });
            if (generation != request) return;
            int changes = 0, problems = 0, copiesCount = 0;
            foreach (var row in review.GetProperty("rows").EnumerateArray())
            {
                bool changed = row.GetProperty("changed").GetBoolean();
                bool copy = row.GetProperty("copy").GetBoolean();
                string error = row.GetProperty("error").ToString();
                if (error.Length != 0) problems++;
                if (changed) { ++changes; if (copy) ++copiesCount; }
                string change = error.Length > 0 ? "Conflict: " + error
                    : !changed ? $"Skip   {row.GetProperty("skip")}"
                    : $"{(copy ? "New copy" : "Move")} → {row.GetProperty("target")}";
                var detail = Stack(Caption(row.GetProperty("source").ToString()), Body(change));
                if (row.GetProperty("photo").GetString() is { } dates) detail.Children.Add(Body(dates));
                if (row.GetProperty("size").ValueKind == JsonValueKind.Array)
                    detail.Children.Add(Caption(string.Join(" × ", Coordinates(row.GetProperty("size"))) + " px"));
                rows.Children.Add(Card(detail));
            }
            pendingSummary = $"{changes - copiesCount} moves, {copiesCount} new copies, {paths.Length - changes} unchanged, {problems} conflicts";
            summary.Text = pendingSummary;
            if (review.GetProperty("valid").GetBoolean())
            {
                ticket = review.GetProperty("ticket").GetUInt64();
                commit.IsEnabled = true;
            }
        }
        async Task Apply(object request)
        {
            var report = await CallAsync(request);
            InvalidateReview();
            journal.Children.Clear();
            var errors = report.GetProperty("errors").EnumerateArray().Select(e => e.ToString()).ToArray();
            summary.Text = $"{report.GetProperty("done")} completed   ·   {errors.Length} errors";
            foreach (var issue in errors) rows.Children.Add(Body(issue));
            Notify(summary.Text, errors.Length == 0 ? InfoBarSeverity.Success : InfoBarSeverity.Warning);
        }
        commit.Click += async (_, _) => await GuardAsync(async () =>
        {
            if (ticket is not ulong approved || !await ConfirmAsync("Apply this exact preview?",
                $"{pendingSummary}\n\nMoves change the original paths. Images are new copies and may lose metadata. Undo stores paths, file identity and checksums in this preview’s profile. Existing files are not replaced.",
                "Apply")) return;
            commit.IsEnabled = false;
            await WhileBusyAsync(() => Apply(new { op = "file.apply", ticket = approved, confirmed = true }));
        });
        async Task History()
        {
            var results = await CallAsync(new { op = "file.history" });
            ulong historyTicket = results.GetProperty("ticket").GetUInt64();
            journal.Children.Clear();
            foreach (var (run, index) in results.GetProperty("runs").EnumerateArray().Select((run, i) => (run, i)))
            {
                var description = string.Join("\r\n", run.GetProperty("items").EnumerateArray().Select(item =>
                    item.GetProperty("copy").GetBoolean() ? $"Remove copy: {item.GetProperty("target")}"
                    : $"Restore: {item.GetProperty("target")} → {item.GetProperty("original")}"));
                async Task Reverse(bool forget)
                {
                    var details = Editor("Recorded changes", "", true);
                    details.Text = description;
                    string action = forget ? "Forget record" : "Undo run";
                    if (!await ReviewDialogAsync(action + "?", Stack(Body(forget
                        ? "Permanently remove undo information without changing any output files."
                        : "Moves original files back and deletes verified copies only. Changed files are skipped."), details), action)) return;
                    await WhileBusyAsync(() => Apply(new { op = forget ? "file.forget" : "file.undo", ticket = historyTicket, index, confirmed = true }));
                }
                journal.Children.Add(Card(Stack(Heading(run.GetProperty("label").ToString()), Body(description),
                    Bar(ActionButton("Review undo", () => Reverse(false)), ActionButton("Forget…", () => Reverse(true))))));
            }
            if (journal.Children.Count == 0) journal.Children.Add(Body("No recorded batches to undo."));
        }
        var rules = Stack(Card(Stack(Columns(kind, first, second), type, help, Bar(add, LocalButton("Remove all rules", () => { steps.Clear(); Refresh(); })), chain)),
            Card(Stack(summary, Bar(ActionButton("Preview changes", () => WhileBusyAsync(Preview), true), commit))), rows,
            ActionButton("Load batch and image history", History), journal);
        return copies ? ImageCopies(picker, rules, InvalidateReview, out resetCopies) : Scroll(picker, rules);
    }
}
