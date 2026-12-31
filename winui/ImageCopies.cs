using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private FrameworkElement ImageCopies(Border picker, StackPanel rules, Action resetRules, out Action resetCopies)
    {
        var workflow = Choice("Workflow", "Convert and resize", "Batch rules and undo");
        var format = Choice("Output format", "PNG", "JPEG", "WebP", "BMP", "TIFF");
        var matte = Choice("Transparency", "Keep alpha", "White", "Black");
        var quality = NumberField("JPEG quality", 88, 1, 100);
        var compress = new CheckBox { Content = "Extra PNG compression (slower)" };
        var size = Choice("Size", "Original", "Long edge", "Fit box");
        var width = NumberField("Width (px)", 1920, 1, 16384);
        var height = NumberField("Height (px)", 1080, 1, 16384);
        const string beside = "Beside each original";
        string? folder = null;
        var location = Body(beside);
        var rows = Stack();
        var results = new List<TextBlock>();
        var summary = Body("Review all images before creating copies.");
        var progress = new ProgressBar { Visibility = Visibility.Collapsed };
        AutomationProperties.SetName(progress, "Image processing progress");
        var preview = new Button { Content = "Preview images", Style = StyleFor("AccentButtonStyle") };
        var create = new Button { Content = "Create copies...", IsEnabled = false };
        bool cancel = false;
        var stop = LocalButton("Stop", () => cancel = true);
        stop.IsEnabled = false;
        ulong? ticket = null;
        void Invalidate()
        {
            ticket = null;
            create.IsEnabled = false;
            rows.Children.Clear();
            results.Clear();
            summary.Text = "Review all images before creating copies.";
        }
        resetCopies = Invalidate;
        void SetFolder(string? path)
        {
            folder = path;
            location.Text = folder ?? beside;
            Invalidate();
        }
        var chooseFolder = ActionButton("Choose folder", async () =>
        {
            if (await OpenFolderAsync() is string path) SetFolder(path);
        });
        var settings = Card(Stack(Heading("New copies"), Columns(format, matte, quality), compress,
            Columns(size, width, height), Caption("Keeps proportions. Smaller images are never enlarged."),
            location, Bar(chooseFolder, LocalButton("Use source folders", () => SetFolder(null)))));
        var ruleHint = Caption("Chain rules and track undo for PNG, JPEG, WebP or BMP files.");
        var options = new ContentControl
        {
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
            Content = Stack(picker, workflow, settings, ruleHint)
        };
        var copies = Stack(Card(Stack(Bar(preview, create, stop), progress, summary,
            Caption("Still images only, up to 48 MP, 16,384 px per side and 256 MiB per file."))), rows);
        void Mode()
        {
            bool convert = workflow.SelectedIndex == 0;
            settings.Visibility = copies.Visibility = ShowIf(convert);
            ruleHint.Visibility = rules.Visibility = ShowIf(!convert);
        }
        void FormatOptions()
        {
            bool alpha = format.SelectedItem as string is "PNG" or "WebP" or "TIFF";
            string? previous = matte.SelectedItem as string;
            string[] choices = alpha ? ["Keep alpha", "White", "Black"] : ["White", "Black"];
            matte.ItemsSource = choices;
            matte.SelectedIndex = Math.Max(0, Array.IndexOf(choices, previous));
            quality.Visibility = ShowIf(format.SelectedIndex == 1);
            compress.Visibility = ShowIf(format.SelectedIndex == 0);
        }
        void SizeOptions()
        {
            width.Header = size.SelectedIndex == 1 ? "Long edge (px)" : "Width (px)";
            width.Visibility = ShowIf(size.SelectedIndex > 0);
            height.Visibility = ShowIf(size.SelectedIndex == 2);
        }
        Mode();
        FormatOptions();
        SizeOptions();
        workflow.SelectionChanged += (_, _) => { Invalidate(); resetRules(); Mode(); };
        format.SelectionChanged += (_, _) => { Invalidate(); FormatOptions(); };
        size.SelectionChanged += (_, _) => { Invalidate(); SizeOptions(); };
        matte.SelectionChanged += (_, _) => Invalidate();
        compress.Click += (_, _) => Invalidate();
        foreach (var box in new[] { width, height, quality }) box.ValueChanged += (_, _) => Invalidate();

        async Task ReviewRow(JsonElement data)
        {
            string path = data.GetProperty("source").ToString();
            var image = new Image { Width = 124, Height = 88, Source = await BitmapAsync(data.GetProperty("png").ToString()) };
            AutomationProperties.SetName(image, Path.GetFileName(path));
            var result = Body("Copy: " + data.GetProperty("target"));
            results.Add(result);
            var details = Stack(Body(path), Caption($"{data.GetProperty("summary")}   {data.GetProperty("details")}"), result);
            var row = new Grid { ColumnSpacing = 14 };
            row.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
            row.ColumnDefinitions.Add(new());
            Grid.SetColumn(details, 1);
            row.Children.Add(image);
            row.Children.Add(details);
            rows.Children.Add(Card(row));
        }

        async Task Process(bool write)
        {
            string[] paths = Selection("images").Paths;
            if (write)
            {
                if (ticket == null || results.Count != paths.Length) return;
                if (!await ConfirmAsync("Create the reviewed copies?",
                    $"{paths.Length} {Picked(format)} copies. Destination: {location.Text}.\n\n" +
                    "Names get a ' - converted' suffix and a number if needed. Metadata is removed. " +
                    "Existing files are never replaced. Stopping keeps completed copies. These exports are not in batch undo.",
                    "Create copies")) return;
            }
            else Invalidate();
            options.IsEnabled = preview.IsEnabled = create.IsEnabled = false;
            stop.IsEnabled = true;
            cancel = false;
            progress.Maximum = paths.Length;
            progress.Value = 0;
            progress.Visibility = Visibility.Visible;
            int completed = 0;
            try
            {
                if (!write)
                {
                    summary.Text = "Checking the selection...";
                    ticket = (await CallAsync(new
                    {
                        op = "image.plan", tool = "images", requested = true, paths, folder,
                        format = Picked(format), size = Picked(size), matte = Picked(matte),
                        width = size.SelectedIndex > 0 ? Number(width) : 1920,
                        height = size.SelectedIndex == 2 ? Number(height) : 1080,
                        quality = format.SelectedIndex == 1 ? Number(quality) : 88,
                        compress = compress.IsChecked == true
                    })).GetUInt64();
                }
                while (completed < paths.Length && !cancel)
                {
                    summary.Text = $"{(write ? "Converting" : "Previewing")} {completed + 1}/{paths.Length}: {Path.GetFileName(paths[completed])}";
                    var data = await CallAsync(new
                    {
                        op = write ? "image.convertCopy" : "image.previewCopy",
                        tool = "images", ticket, requested = true, confirmed = write
                    });
                    while (data.TryGetProperty("working", out _))
                    {
                        progress.Value = completed + data.GetProperty("percent").GetInt32() / 100.0;
                        await Task.Delay(60);
                        if (cancel) summary.Text = "Stopping...";
                        data = await CallAsync(new
                        {
                            op = cancel ? "image.cancelCopies" : "image.copyStatus", tool = "images", ticket, requested = true
                        });
                    }
                    if (data.TryGetProperty("canceled", out _)) break;
                    if (write)
                    {
                        results[completed].Text = $"Saved: {data.GetProperty("path")}\n{data.GetProperty("details")}   " +
                            $"{data.GetProperty("bytes").GetUInt64():N0} bytes";
                        results[completed].IsTextSelectionEnabled = true;
                    }
                    else await ReviewRow(data);
                    progress.Value = ++completed;
                }
                if (cancel && (!write || completed < paths.Length))
                {
                    await CallAsync(new { op = "image.cancelCopies", tool = "images", ticket, requested = true });
                    summary.Text = write ? $"Stopped. Kept {completed} completed copies." : "Preview stopped. No files written.";
                }
                else if (write) summary.Text = $"Created {completed} new copies. Originals unchanged.";
                else
                {
                    summary.Text = $"{completed} previews ready. Check the results below before saving.";
                    create.IsEnabled = true;
                }
            }
            finally
            {
                if (!create.IsEnabled) ticket = null;
                if (!cancel && completed != paths.Length)
                    summary.Text = write ? $"Stopped after {completed} saved copies. Check the results below." : "Preview incomplete. No files written.";
                options.IsEnabled = preview.IsEnabled = true;
                stop.IsEnabled = false;
                progress.Visibility = Visibility.Collapsed;
            }
        }
        preview.Click += async (_, _) => await GuardAsync(() => WhileBusyAsync(() => Process(false)));
        create.Click += async (_, _) => await GuardAsync(() => WhileBusyAsync(() => Process(true)));
        return Scroll(options, copies, rules);
    }
}
