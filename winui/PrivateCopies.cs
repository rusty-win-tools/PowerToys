using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage;
using Windows.Storage.Streams;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private static async Task PublishPrivateAsync(JsonElement result)
    {
        var package = new DataPackage();
        using var stream = new InMemoryRandomAccessStream();
        if (result.TryGetProperty("png", out var image))
        {
            await FillStreamAsync(stream, image.ToString());
            package.SetBitmap(RandomAccessStreamReference.CreateFromStream(stream));
        }
        else if (result.TryGetProperty("files", out var paths))
        {
            var items = new List<IStorageItem>();
            foreach (var item in paths.EnumerateArray())
            {
                string path = item.GetProperty("path").ToString();
                if (item.GetProperty("folder").GetBoolean()) items.Add(await StorageFolder.GetFolderFromPathAsync(path));
                else items.Add(await StorageFile.GetFileFromPathAsync(path));
            }
            package.SetStorageItems(items, true);
        }
        else package.SetText(result.GetProperty("text").ToString());
        if (!Clipboard.SetContentWithOptions(package, new ClipboardContentOptions { IsAllowedInHistory = false, IsRoamable = false }))
            throw new InvalidOperationException("Clipboard busy. Try again.");
        Clipboard.Flush();
    }

    private FrameworkElement PrivateCopies(TextBox input, Action saved)
    {
        var search = SearchBox("Search labels, copied text or file paths");
        toolSearches["recall"] = search;
        var filter = Choice("Show", "All", "Pinned", "Text", "Images", "Files", "Snippets");
        var days = Choice("Keep unpinned copies", "1 day", "7 days", "30 days");
        var list = new ListView { Height = 265 };
        var order = new ListView { Height = 164 };
        AutomationProperties.SetName(list, "Private copies");
        AutomationProperties.SetName(order, "Selected copies in order");
        var separator = Choice("Between copies");
        var detail = Stack();
        var open = Stack();
        var notice = Body("Private history is closed. Clipboard capture starts off every session.");
        var capture = Body("Capture off");
        var picks = new List<JsonElement>();
        JsonElement[] rows = [];
        bool opened = false, watching = false, busy = false;
        int detailVersion = 0;
        var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(380) };
        var watch = new Button { Content = "Enable capture…" };
        var stop = new Button { Content = "Pause capture" };
        watch.Click += async (_, _) => await GuardAsync(() => Run(async () =>
        {
            if (!await ConfirmAsync("Save new clipboard copies while this toolbox is open?",
                "Save text, pictures and file paths in your account’s encrypted local history. Some apps may copy private information without marking it for exclusion. Pause before copying sensitive information. No existing clipboard data is imported.", "Enable once")) return;
            await CallAsync(new { op = "clip.start", owner = Hwnd.ToInt64(), requested = true, confirmed = true });
            SetCapture(true);
        }));
        stop.Click += async (_, _) => await GuardAsync(async () =>
        {
            await CallAsync(new { op = "clip.stop" });
            SetCapture(false);
        });
        void SetCapture(bool enabled)
        {
            watching = enabled;
            watch.Visibility = ShowIf(!enabled);
            stop.Visibility = ShowIf(enabled);
            capture.Text = enabled ? "Capture on   ·   New clipboard items will be saved" : "Capture off";
            if (enabled) timer.Start(); else timer.Stop();
        }
        async Task Run(Func<Task> action)
        {
            if (busy) return;
            busy = true;
            try { await WhileBusyAsync(action); }
            finally { busy = false; }
        }
        static ulong Ticket(JsonElement item) => item.GetProperty("ticket").GetUInt64();
        static object Reference(JsonElement item) => new { id = item.GetProperty("id").GetUInt64(), ticket = Ticket(item) };
        JsonElement Selected() => list.SelectedIndex >= 0 && list.SelectedIndex < rows.Length
            ? rows[list.SelectedIndex] : throw new InvalidOperationException("Select a copy.");
        void ShowPicks(int selected)
        {
            order.ItemsSource = picks.Select((item, i) => $"{i + 1}. {item.GetProperty("title")}").ToArray();
            if (picks.Count > 0) order.SelectedIndex = Math.Clamp(selected, 0, picks.Count - 1);
        }
        void Show(JsonElement data)
        {
            if (!data.TryGetProperty("items", out var entries)) return;
            int old = order.SelectedIndex;
            ulong? selected = list.SelectedIndex >= 0 ? Ticket(Selected()) : null;
            var tickets = data.GetProperty("valid").EnumerateArray().Select(id => id.GetUInt64()).ToHashSet();
            if (picks.RemoveAll(item => !tickets.Contains(Ticket(item))) > 0) ShowPicks(old);
            rows = entries.EnumerateArray().ToArray();
            ++detailVersion;
            detail.Children.Clear();
            list.ItemsSource = rows.Select(item => $"{item.GetProperty("title")}\n{item.GetProperty("subtitle")}").ToArray();
            list.SelectedIndex = Array.FindIndex(rows, item => Ticket(item) == selected);
            int unreadable = data.GetProperty("unreadable").GetInt32();
            notice.Text = $"{rows.Length} matching copies   ·   {tickets.Count}/200 saved" +
                (unreadable > 0 ? $"   ·   {unreadable} unreadable items left untouched" : "");
            if (!opened)
            {
                days.SelectedIndex = data.GetProperty("days").GetInt32() switch { 1 => 0, 30 => 2, _ => 1 };
                separator.ItemsSource = Strings(data.GetProperty("separators"));
                separator.SelectedIndex = 0;
            }
            SetCapture(data.GetProperty("watching").GetBoolean());
            opened = true;
            open.Visibility = Visibility.Visible;
        }
        async Task Refresh(string op, JsonElement? item = null, string? title = null, string? body = null)
        {
            Show(await CallAsync(new
            {
                op, requested = true, confirmed = op is "clip.pin" or "clip.remove" or "clip.retention" or "clip.clear" or "clip.save",
                filter = filter.SelectedIndex, query = search.Text, item = item.HasValue ? Reference(item.Value) : null,
                title, body, days = new[] { 1, 7, 30 }[days.SelectedIndex]
            }));
        }
        async Task Edit(JsonElement? item)
        {
            var title = LineField("Name", item?.GetProperty("title").ToString() ?? "", 180);
            bool snippet = !item.HasValue || item.Value.GetProperty("kind").ToString() == "Snippet";
            var fields = Stack(title);
            var body = Editor("Private snippet", "Up to 1 MiB");
            string draft = input.Text;
            if (snippet)
            {
                body.Text = item.HasValue
                    ? (await CallAsync(new { op = "clip.full", item = Reference(item.Value), requested = true, confirmed = true })).GetProperty("text").ToString()
                    : draft;
                fields.Children.Add(body);
            }
            fields.Children.Add(Body("The name and contents are stored locally, protected for this Windows account."));
            if (!await ReviewDialogAsync(snippet ? "Save snippet?" : "Rename copy?", fields, "Save")) return;
            await Refresh("clip.save", item, title.Text, snippet ? body.Text : null);
            if (!item.HasValue && input.Text == draft && body.Text == draft) saved();
        }
        async Task Inspect()
        {
            int request = ++detailVersion;
            detail.Children.Clear();
            if (list.SelectedIndex < 0 || !opened) return;
            var item = Selected();
            var data = await CallAsync(new { op = "clip.detail", requested = true, item = Reference(item) });
            FrameworkElement view;
            if (data.TryGetProperty("png", out var png))
                view = new Image { Source = await BitmapAsync(png.ToString()), Height = 175 };
            else
            {
                var text = Editor("Preview", "", true);
                text.Height = 160;
                text.Text = data.GetProperty("text").ToString();
                view = text;
            }
            if (request != detailVersion) return;
            detail.Children.Add(view);
            detail.Children.Add(Caption(data.GetProperty("info").ToString()));
            var copy = ActionButton("Copy original…", () => Run(async () =>
            {
                if (!await ConfirmAsync("Replace clipboard?", "Copy the original item. No app is opened. File references require the original local files.", "Copy")) return;
                await PublishPrivateAsync(await CallAsync(new { op = "clip.full", requested = true, confirmed = true, item = Reference(item) }));
                Notify("Copied.", InfoBarSeverity.Success);
            }));
            var pin = ActionButton(item.GetProperty("pinned").GetBoolean() ? "Unpin" : "Pin", () => Run(() => Refresh("clip.pin", item)));
            detail.Children.Add(Bar(copy, pin));
        }
        list.SelectionChanged += async (_, _) => await GuardAsync(Inspect);
        var load = ActionButton("Load private copies", () => Run(() => Refresh("clip.load")));
        var close = ActionButton("Close history", () => Run(async () =>
        {
            await CallAsync(new { op = "clip.close" });
            SetCapture(false);
            opened = false;
            rows = [];
            ++detailVersion;
            picks.Clear();
            ShowPicks(-1);
            detail.Children.Clear();
            list.ItemsSource = null;
            search.Text = "";
            open.Visibility = Visibility.Collapsed;
            notice.Text = "Private history closed. Compose text has not been changed.";
        }));
        var remove = ActionButton("Remove…", () => Run(async () =>
        {
            var item = Selected();
            if (await ConfirmAsync("Remove this copy?", "This forgets the saved item only. Original files and the Windows clipboard are unchanged.", "Remove"))
                await Refresh("clip.remove", item);
        }));
        var pick = ActionButton("Add to selection", () =>
        {
            var item = Selected();
            if (!item.GetProperty("composable").GetBoolean()) throw new InvalidOperationException("Choose text or a snippet.");
            if (!picks.Any(row => Ticket(row) == Ticket(item))) picks.Add(item);
            ShowPicks(picks.FindIndex(row => Ticket(row) == Ticket(item)));
            return Task.CompletedTask;
        });
        void Move(int delta)
        {
            int from = order.SelectedIndex;
            int to = from + delta;
            if (from < 0 || to < 0 || to >= picks.Count) return;
            if (delta == 0) picks.RemoveAt(from);
            else (picks[from], picks[to]) = (picks[to], picks[from]);
            ShowPicks(to);
        }
        async Task<string> Combined() => (await CallAsync(new
        {
            op = "clip.combine", requested = true, selected = picks.Select(Reference).ToArray(), separator = Picked(separator)
        })).ToString();
        var compose = ActionButton("Insert in Compose", () => Run(async () =>
        {
            string prior = input.Text;
            string text = await Combined();
            if (prior != input.Text) throw new InvalidOperationException("Draft changed. Try inserting again.");
            input.SelectedText = text;
            input.Focus(FocusState.Programmatic);
            input.StartBringIntoView();
        }), true);
        var combine = ActionButton("Copy combined…", () => Run(async () =>
        {
            var review = Editor("Combined text", "", true);
            string text = await Combined();
            review.Text = text;
            if (!await ReviewDialogAsync("Copy combined text?", review, "Copy")) return;
            if (text != await Combined()) throw new InvalidOperationException("Selection changed. Review the copies again.");
            await CopyAsync(text);
        }));
        var retention = ActionButton("Apply retention…", () => Run(async () =>
        {
            if (await ConfirmAsync("Change retention?", $"Permanently forget unpinned history older than {Picked(days)}. Pins and snippets are kept.", "Apply"))
                await Refresh("clip.retention");
        }));
        var clear = ActionButton("Clear history…", () => Run(async () =>
        {
            if (await ConfirmAsync("Remove all unpinned history?", "This includes copies outside the current filter. Pins, snippets and original files are kept.", "Clear"))
                await Refresh("clip.clear");
        }));
        timer.Tick += async (_, _) =>
        {
            if (!watching || busy || hostCheckingClose || hostDialog) return;
            await GuardAsync(() => Run(async () =>
            {
                try { await Refresh("clip.poll"); }
                catch (PreviewException ex) when (ex.Disconnected)
                {
                    SetCapture(false);
                    throw;
                }
            }));
        };
        liveChecks.Add(() => watching);
        cleanup.Add(timer.Stop);
        open.Visibility = Visibility.Collapsed;
        open.Children.Add(Bar(watch, stop, close));
        open.Children.Add(Columns(filter, search));
        open.Children.Add(Bar(ActionButton("Search", () => Run(() => Refresh("clip.search"))),
            ActionButton("New snippet", () => Run(() => Edit(null))), ActionButton("Edit name or snippet", () => Run(() => Edit(Selected()))), remove));
        open.Children.Add(Columns(list, detail));
        open.Children.Add(Bar(pick, LocalButton("Move up", () => Move(-1)), LocalButton("Move down", () => Move(1)), LocalButton("Remove pick", () => Move(0))));
        open.Children.Add(Columns(order, Stack(separator, compose, combine)));
        open.Children.Add(days);
        open.Children.Add(Bar(retention, clear));
        return Card(Stack(Heading("Private copies"), capture, load, notice, open));
    }
}
