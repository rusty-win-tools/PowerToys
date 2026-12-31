using System.Text;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Data.Pdf;
using Windows.Media.Core;
using Windows.Media.Playback;
using Windows.Storage;
using Windows.Storage.Streams;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private FrameworkElement HashFiles()
    {
        var algo = Choice("Algorithm", "SHA-256", "SHA-512");
        var expected = LineField("Expected digest (optional)", limit: 512);
        var report = Editor("Checksums", "Results appear here as each file finishes.", true);
        var progress = Body("Each file is streamed locally. An optional checksum is compared with every file.");
        var busy = new ProgressBar { IsIndeterminate = true, Visibility = Visibility.Collapsed };
        bool cancel = false;
        var stop = LocalButton("Stop", () => cancel = true);
        stop.IsEnabled = false;
        async Task Compute()
        {
            var paths = Selection("integrity").Paths;
            var buffer = new StringBuilder();
            cancel = false;
            stop.IsEnabled = true;
            algo.IsEnabled = expected.IsEnabled = false;
            busy.Visibility = Visibility.Visible;
            int count = 0;
            try
            {
                var data = await CallAsync(new { op = "file.hash", requested = true, paths, large = algo.SelectedIndex == 1, expected = expected.Text });
                while (true)
                {
                    foreach (var row in data.GetProperty("rows").EnumerateArray())
                    {
                        ++count;
                        if (row.TryGetProperty("error", out var issue)) buffer.AppendLine($"{row.GetProperty("path")}   ·   {issue}");
                        else buffer.AppendLine($"{row.GetProperty("digest")}  {row.GetProperty("path")}  {row.GetProperty("status")}");
                    }
                    report.Text = buffer.ToString();
                    bool done = data.GetProperty("done").GetBoolean();
                    progress.Text = $"{(done ? "Finished" : cancel ? "Stopped" : "Hashing")}   ·   {count}/{paths.Length} files   ·   {data.GetProperty("bytes").GetUInt64():N0} bytes";
                    if (done || cancel) break;
                    data = await CallAsync(new { op = "file.hashNext" });
                }
            }
            finally
            {
                busy.Visibility = Visibility.Collapsed;
                stop.IsEnabled = false;
                algo.IsEnabled = expected.IsEnabled = true;
                await CallAsync(new { op = "file.hashStop" });
            }
        }
        return Scroll(
            InputPicker("integrity", "Choose up to 256 files of any size.", () => report.Text = ""),
            Card(Stack(Columns(algo, expected), Bar(ActionButton("Compute", () => WhileBusyAsync(Compute), true), stop), progress, busy)),
            Card(Stack(report, Bar(ActionButton("Copy", () => CopyAsync(report.Text)),
                ActionButton("Export", () => ExportTextAsync("checksums", report.Text))))));
    }

    private FrameworkElement FileFinder()
    {
        var query = SearchBox("Path fragments   ·   Ctrl+F");
        toolSearches["finder"] = query;
        var include = LineField("Include globs", limit: 1024);
        var exclude = LineField("Exclude globs", limit: 1024);
        var kind = Choice("Kind", "All", "Files", "Folders");
        var sensitive = new CheckBox { Content = "Case sensitive" };
        var hidden = new CheckBox { Content = "Hidden items" };
        var build = new CheckBox { Content = "Build folders" };
        var ignores = new CheckBox { Content = "Use ignore files", IsChecked = true };
        var items = new ListView { Height = 250 };
        AutomationProperties.SetName(items, "Ranked results");
        var status = Body("Only the selected folders are searched. Results include up to 1,000 top matches.");
        bool cancel = false;
        var stop = LocalButton("Stop", () => cancel = true);
        stop.IsEnabled = false;
        var results = new List<(string Path, bool Folder)>();
        void Reset()
        {
            results.Clear();
            items.ItemsSource = null;
        }
        async Task Run()
        {
            var paths = Selection("finder").Paths;
            if (!await ConfirmAsync("Search selected folders?",
                $"Read file and folder names recursively in {paths.Length} selected folder(s). Ignore files are read only if enabled. No search history is written.",
                "Search")) return;
            cancel = false;
            stop.IsEnabled = true;
            Reset();
            try
            {
                var reply = await CallAsync(new
                {
                    op = "file.find", paths, requested = true, query = query.Text, include = include.Text, exclude = exclude.Text, kind = Picked(kind),
                    @case = sensitive.IsChecked == true, hidden = hidden.IsChecked == true, build = build.IsChecked == true, ignores = ignores.IsChecked == true
                });
                while (true)
                {
                    status.Text = $"{reply.GetProperty("stage")}   ·   {reply.GetProperty("matches")} matches in {reply.GetProperty("count")} items   ·   " +
                        $"{reply.GetProperty("skipped")} skipped   ·   {reply.GetProperty("errors")} errors";
                    if (reply.GetProperty("done").GetBoolean()) break;
                    reply = await CallAsync(new { op = cancel ? "file.findStop" : "file.findNext" });
                }
                foreach (var hit in reply.GetProperty("items").EnumerateArray())
                    results.Add((hit.GetProperty("path").ToString(), hit.GetProperty("folder").GetBoolean()));
                items.ItemsSource = results.Select(hit => hit.Path).ToArray();
            }
            finally { stop.IsEnabled = false; }
        }
        (string Path, bool Folder) Selected() => items.SelectedIndex >= 0 ? results[items.SelectedIndex]
            : throw new InvalidOperationException("Select a search result.");
        var show = ActionButton("Show in Explorer", async () =>
        {
            var (path, folder) = Selected();
            if (await ConfirmAsync("Select this item in Explorer?", path, "Show"))
                await CallAsync(new { op = "file.reveal", folder, paths = new[] { path }, confirmed = true });
        });
        return Scroll(InputPicker("finder", "Choose a folder or drop up to 8 folders.", Reset),
            Card(Stack(query, Columns(kind, include, exclude), Bar(sensitive, hidden, build, ignores),
                Bar(ActionButton("Search", () => WhileBusyAsync(Run), true), stop, LocalButton("Clear results", Reset)))),
            Card(Stack(status, items, Bar(ActionButton("Copy path", () => CopyAsync(Selected().Path)), show,
                ActionButton("Use in tool", () => ReviewToolInputsAsync([Selected().Path]))))));
    }

    private FrameworkElement FileLocks()
    {
        var results = Stack();
        var message = Body("Review running processes reported by Windows Restart Manager. This does not close apps or unlock files.");
        var run = ActionButton("Inspect locks", async () =>
        {
            var input = Selection("locks");
            var detail = input.Folders
                ? "Inspect up to 256 files in the selected folders, skipping hidden, ignored and build folders. Folder results may be incomplete."
                : $"Inspect {input.Paths.Length} selected file(s) for open handles.";
            if (!await ConfirmAsync("List processes using these files?", detail + " Results may contain executable paths.", "Inspect")) return;
            await WhileBusyAsync(async () =>
            {
                var response = await CallAsync(new { op = "file.locks", paths = input.Paths, folders = input.Folders, requested = true });
                var rows = response.GetProperty("items").EnumerateArray().ToArray();
                message.Text = $"{rows.Length} processes reported for {response.GetProperty("checked")} files. " +
                    $"{response.GetProperty("skipped")} skipped. {(response.GetProperty("capped").GetBoolean() ? "Scan limit reached. " : "")}A missing result does not prove a file is free.";
                results.Children.Clear();
                foreach (var row in rows)
                {
                    string path = row.GetProperty("image").ToString();
                    var item = Stack(Heading(row.GetProperty("name").ToString()),
                        Caption($"PID {row.GetProperty("pid")}   ·   {row.GetProperty("kind")}"), Body(row.GetProperty("advice").ToString()));
                    if (path != "") item.Children.Add(Row(new FontIcon { Glyph = "\uE8B7" }, Body(path), ActionButton("Copy path", () => CopyAsync(path))));
                    results.Children.Add(Card(item));
                }
            });
        }, true);
        return Scroll(InputPicker("locks", "Select files or a folder.", () => results.Children.Clear()),
            Bar(run, LocalButton("Forget results", () => results.Children.Clear())), message, results);
    }

    private FrameworkElement FilePeek()
    {
        var file = Choice("File or folder");
        var kind = Choice("View", "Auto", "Details", "Text", "Hex", "Image", "PDF", "Media");
        var content = Editor("Read-only preview", "Choose a file and select Read.", true);
        content.Height = 310;
        var filter = SearchBox("Find in this preview   ·   Ctrl+F");
        toolSearches["peek"] = filter;
        var find = LocalButton("Find next", () =>
        {
            if (filter.Text.Length == 0 || content.Text.Length == 0) return;
            int from = Math.Min(content.Text.Length, content.SelectionStart + content.SelectionLength);
            int index = content.Text.IndexOf(filter.Text, from, StringComparison.OrdinalIgnoreCase);
            if (index < 0) index = content.Text.IndexOf(filter.Text, StringComparison.OrdinalIgnoreCase);
            if (index < 0) { Notify("No matches in this preview."); return; }
            content.Focus(FocusState.Programmatic);
            content.Select(index, filter.Text.Length);
        });
        var search = Row(new FontIcon { Glyph = "\uE721" }, filter, find);
        var player = new MediaPlayerElement { AutoPlay = false, AreTransportControlsEnabled = true, Height = 345, Visibility = Visibility.Collapsed };
        MediaPlayer? playback = null;
        MediaSource? media = null;
        IRandomAccessStreamWithContentType? mediaStream = null;
        var picture = new Image { Stretch = Stretch.Uniform };
        var viewport = new ScrollViewer
        {
            Content = picture, ZoomMode = ZoomMode.Enabled, MinZoomFactor = 0.25f, MaxZoomFactor = 8,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Auto, Height = 350, Visibility = Visibility.Collapsed
        };
        var status = Body("Auto: folders, text, Office, ZIP, images, PDF and media. Media never starts automatically.");
        PdfDocument? pdf = null;
        InMemoryRandomAccessStream? stream = null;
        uint page = 0;
        int version = 0;
        var counter = Label("");
        async Task ShowPdf(uint index)
        {
            var doc = pdf;
            if (doc == null || index >= doc.PageCount) return;
            int current = ++version;
            using var item = doc.GetPage(index);
            using var pixels = new InMemoryRandomAccessStream();
            double scale = 1400 / Math.Max(item.Size.Width, item.Size.Height);
            if (!double.IsFinite(scale) || scale <= 0) throw new InvalidOperationException("Cannot display an empty PDF page.");
            await item.RenderToStreamAsync(pixels, new PdfPageRenderOptions
            {
                DestinationWidth = (uint)Math.Max(1, item.Size.Width * scale),
                DestinationHeight = (uint)Math.Max(1, item.Size.Height * scale)
            });
            var bitmap = new BitmapImage();
            pixels.Seek(0);
            await bitmap.SetSourceAsync(pixels);
            if (current != version) return;
            picture.Source = bitmap;
            page = index;
            counter.Text = $"{page + 1} of {doc.PageCount}";
        }
        var pages = Bar(ActionButton("Previous page", () => ShowPdf(page == 0 ? 0 : page - 1)),
            counter, ActionButton("Next page", () => ShowPdf(page + 1)));
        var zoom = Bar(LocalButton("−", () => viewport.ChangeView(null, null, Math.Max(0.25f, viewport.ZoomFactor / 1.25f))),
            LocalButton("Reset zoom", () => viewport.ChangeView(0, 0, 1f)),
            LocalButton("+", () => viewport.ChangeView(null, null, Math.Min(8, viewport.ZoomFactor * 1.25f))));
        var copy = ActionButton("Copy text", () => CopyAsync(content.Text));
        void Clear()
        {
            ++version;
            content.Text = "";
            picture.Source = null;
            pdf = null;
            stream?.Dispose();
            stream = null;
            if (playback != null)
            {
                playback.Pause();
                playback.Source = null;
                player.SetMediaPlayer(null);
                playback.Dispose();
                playback = null;
            }
            media?.Dispose();
            media = null;
            mediaStream?.Dispose();
            mediaStream = null;
            player.Visibility = zoom.Visibility = pages.Visibility = viewport.Visibility = Visibility.Collapsed;
            search.Visibility = content.Visibility = copy.Visibility = Visibility.Visible;
        }
        cleanup.Add(Clear);
        pauseMedia = () => playback?.Pause();
        void Bind()
        {
            Clear();
            file.ItemsSource = toolInputs.GetValueOrDefault("peek")?.Paths;
            file.SelectedIndex = file.Items.Count > 0 ? 0 : -1;
        }
        var picker = InputPicker("peek", "Choose files or a folder. Nothing is executed or edited.", Bind);
        file.SelectionChanged += (_, _) => Clear();
        kind.SelectionChanged += (_, _) => Clear();
        Bind();
        async Task Read()
        {
            string[] paths = [Picked(file)];
            Clear();
            int request = version;
            var mode = Picked(kind);
            bool folder = Selection("peek").Folders;
            if (folder && mode == "Auto" && !await ConfirmAsync("List this folder?", $"Read up to 5,000 immediate names and sizes only.\n{paths[0]}", "List")) return;
            var data = await CallAsync(new
            {
                op = mode is "Text" or "Hex" ? "file.peek" : "file.document", paths, mode, folder, hex = mode == "Hex", requested = true
            });
            if (data.TryGetProperty("media", out var mime))
            {
                try
                {
                    if (version != request) return;
                    var local = await StorageFile.GetFileFromPathAsync(paths[0]);
                    var input = await local.OpenReadAsync();
                    if (version != request) { input.Dispose(); return; }
                    mediaStream = input;
                    media = MediaSource.CreateFromStream(input, mime.ToString());
                    var active = new MediaPlayer { AutoPlay = false, Volume = 0.5 };
                    playback = active;
                    active.CommandManager.IsEnabled = false;
                    active.MediaFailed += (_, _) => DispatcherQueue.TryEnqueue(() =>
                    {
                        if (playback == active) status.Text = "Windows cannot play this file or codec.";
                    });
                    player.SetMediaPlayer(active);
                    active.Source = media;
                    player.Visibility = Visibility.Visible;
                    search.Visibility = content.Visibility = copy.Visibility = Visibility.Collapsed;
                    status.Text = "Local media   ·   Press Play to start.";
                }
                catch { Clear(); throw; }
                finally { await CallAsync(new { op = "file.mediaOpened" }); }
                return;
            }
            if (version != request) return;
            if (data.TryGetProperty("text", out var text))
            {
                content.Text = text.ToString();
                status.Text = data.GetProperty("info").ToString() +
                    (data.TryGetProperty("truncated", out var shortView) && shortView.GetBoolean() ? "   ·   Partial preview" : "");
                return;
            }
            if (data.TryGetProperty("png", out var png))
            {
                var bitmap = await BitmapAsync(png.ToString());
                if (version != request) return;
                picture.Source = bitmap;
                status.Text = data.GetProperty("info").ToString();
            }
            else
            {
                var current = new InMemoryRandomAccessStream();
                try
                {
                    await FillStreamAsync(current, data.GetProperty("pdf").ToString());
                    var doc = await PdfDocument.LoadFromStreamAsync(current);
                    if (version != request) return;
                    stream = current;
                    pdf = doc;
                    await ShowPdf(0);
                    if (pdf != doc) return;
                    status.Text = "Rendered PDF   ·   Links are not interactive";
                    pages.Visibility = Visibility.Visible;
                }
                finally { if (stream != current) current.Dispose(); }
            }
            zoom.Visibility = viewport.Visibility = Visibility.Visible;
            search.Visibility = content.Visibility = copy.Visibility = Visibility.Collapsed;
        }
        return Scroll(picker, Card(Stack(Columns(file, kind), Bar(ActionButton("Read", () => WhileBusyAsync(Read), true),
            LocalButton("Clear preview", Clear), copy), status, Caption("Text: first 2 MiB. Hex: 128 KiB. Images: 96 MiB / 32 MP. PDF: 16 MiB."))),
            search, content, pages, zoom, viewport, player);
    }
}
