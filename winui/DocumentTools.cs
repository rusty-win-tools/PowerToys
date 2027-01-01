using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private FrameworkElement DocumentTool(string key)
    {
        var (label, hint, intro) = key switch
        {
            "templates" => ("Blueprint", "Use {{title}}, {{author}}, {{date}} and {{time}}",
                "Generate a local document without overwriting a file. Unknown placeholders remain unchanged."),
            "hosts" => ("Hosts file copy", "Enter an IPv4 or IPv6 address, then one or more aliases",
                "Check names and duplicate or conflicting addresses. The Windows hosts file is never modified."),
            "registry" => ("Registry file text", "Paste .reg entries or read a selected file",
                "Review keys, deletions and values as text. No registry keys are read or modified."),
            _ => ("Temporary variables", "One NAME=value per line. Use # for comments.",
                "Variables apply only to the chosen child process. The toolbox does not save a profile unless you export a copy.")
        };
        bool template = key == "templates", profile = key == "profiles";
        var input = Editor(label, hint);
        var output = Editor(template ? "Generated document" : "Review", "No result yet.", true);
        var title = LineField("Title", limit: 120);
        var author = LineField("Author", limit: 80);
        var search = SearchBox("Filter entries and warnings");
        search.Visibility = ShowIf(!template && !profile);
        if (!template && !profile) toolSearches[key] = search;
        var templateFields = Columns(title, author);
        templateFields.Visibility = ShowIf(template);
        var status = Body(intro);
        string program = "";
        bool modified = false;
        int version = 0;
        unsavedChecks.Add(() => modified);
        void Invalidate()
        {
            ++version;
            output.Text = "";
            status.Text = intro;
        }
        foreach (var field in new[] { input, title, author }) field.TextChanging += (_, _) =>
        {
            modified = input.Text.Length > 0 || title.Text.Length > 0 || author.Text.Length > 0;
            Invalidate();
        };
        search.TextChanging += (_, _) => Invalidate();
        var picker = InputPicker(key, key == "registry" ? "Select one .reg file (up to 512 KiB)." : "Select one UTF-8 or UTF-16 LE file (up to 512 KiB).");
        async Task Read()
        {
            int prior = version;
            var paths = Selection(key).Paths;
            var text = (await CallAsync(new { op = "doc.load", paths })).ToString();
            if (version != prior || modified && !await ConfirmAsync("Replace editor text?", "Your current edits will be discarded.", "Replace")) return;
            input.Text = text;
            modified = false;
        }
        async Task Review(bool launch)
        {
            if (launch && program == "") throw new InvalidOperationException("Choose an executable first.");
            int prior = version;
            var result = await CallAsync(new
            {
                op = "doc.review", tool = key, text = input.Text, title = title.Text, author = author.Text,
                query = search.Text, program = launch ? program : ""
            });
            if (version != prior)
            {
                if (launch) await CallAsync(new { op = "doc.cancel" });
                return;
            }
            output.Text = result.GetProperty("text").ToString();
            status.Text = result.GetProperty("info").ToString();
            if (!launch) return;
            var values = Editor("Overrides", "", true);
            values.Text = output.Text;
            if (!await ReviewDialogAsync("Launch this program once?", Stack(Body(program), values,
                Body("No arguments. Environment variables can change what a program loads or does. Use only trusted programs and values.")), "Launch"))
            {
                await CallAsync(new { op = "doc.cancel" });
                return;
            }
            await WhileBusyAsync(async () =>
            {
                await CallAsync(new { op = "doc.launch", ticket = result.GetProperty("ticket").GetUInt64(), confirmed = true });
                Notify("App started with temporary variables.", InfoBarSeverity.Success);
            });
        }
        var programName = Body("No executable selected");
        var programs = Card(Stack(programName, Bar(ActionButton("Choose EXE", async () =>
        {
            if (await OpenFileAsync(".exe") is not string path) return;
            Invalidate();
            programName.Text = program = path;
        }), ActionButton("Review launch…", () => Review(true)))));
        programs.Visibility = ShowIf(profile);
        async Task SaveInput()
        {
            if (profile && !await ConfirmAsync("Export variables in plain text?", "Anyone with access to the new file can read these values. Do not include secrets.", "Continue")) return;
            int prior = version;
            if (await ExportTextAsync(key, input.Text, profile ? "env" : "txt") && prior == version) modified = false;
        }
        var clear = ActionButton("Clear", async () =>
        {
            if (modified && !await ConfirmAsync("Clear your edits?", "The original file is unaffected.", "Clear")) return;
            input.Text = title.Text = author.Text = search.Text = program = "";
            programName.Text = "No executable selected";
            modified = false;
            Invalidate();
        });
        var inputPanel = Card(Stack(input, Bar(ActionButton("Read selection", Read), ActionButton("Save copy", SaveInput), clear)));
        var outputPanel = Card(Stack(output, Bar(ActionButton("Copy", () => CopyAsync(output.Text)),
            ActionButton("Export result", () => ExportTextAsync(template ? "document" : "review", output.Text, template ? "md" : "txt")))));
        return Scroll(picker, templateFields, search, RustyUi.Pair(inputPanel, outputPanel, 705),
            Bar(ActionButton(template ? "Generate" : "Review", () => Review(false), true)), status, programs);
    }

    private FrameworkElement CommandLookup()
    {
        var command = LineField("Command name", limit: 160);
        command.PlaceholderText = "Leave blank to check folder availability";
        toolSearches["path"] = command;
        var filter = SearchBox("Filter by folder or status");
        var listing = Editor("PATH order", "Nothing has been read.", true);
        var status = Body("Checks local directories from this process’s PATH. No commands run.");
        async Task Check()
        {
            if (!await ConfirmAsync("Inspect PATH folders?", "Read up to 256 entries and check for the named command locally. Network drives are skipped.", "Inspect")) return;
            var result = await CallAsync(new { op = "doc.lookup", command = command.Text, query = filter.Text, requested = true });
            listing.Text = result.GetProperty("text").ToString();
            status.Text = result.GetProperty("info").ToString();
        }
        command.KeyDown += async (_, e) =>
        {
            if (e.Key != VirtualKey.Enter) return;
            e.Handled = true;
            await GuardAsync(Check);
        };
        return Scroll(Card(Stack(command, filter, Bar(ActionButton("Inspect PATH", Check, true), LocalButton("Clear results", () => listing.Text = "")))),
            Card(Stack(status, listing, ActionButton("Copy report", () => CopyAsync(listing.Text)))));
    }
}
