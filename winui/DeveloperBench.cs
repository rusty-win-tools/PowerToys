using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.UI;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private FrameworkElement DeveloperBench()
    {
        var query = SearchBox("Find a tool   ·   Ctrl+F");
        toolSearches["devtools"] = query;
        var group = Choice("Group", "All");
        var menu = new ListView { ItemContainerStyle = StyleFor("ResultItem"), MaxHeight = 500 };
        AutomationProperties.SetName(menu, "Developer tools");
        var count = Note("Loading catalog…");
        var current = Heading("Choose a developer tool");
        current.TextWrapping = TextWrapping.Wrap;
        var help = Body("");
        var reset = LocalButton("Show all tools", () => { group.SelectedIndex = 0; query.Text = ""; });
        reset.Visibility = Visibility.Collapsed;
        var parameters = Stack();
        var first = Editor("Input", "Type, paste or load plain text (128 KiB limit)");
        var second = Editor("Second input", "");
        first.Height = second.Height = 160;
        var raw = new CheckBox { Content = "Use raw file instead of input (up to 16 MiB)" };
        var output = Editor("Result", "Run a tool to produce output", true);
        var feedback = Body("");
        var colors = new GridView { SelectionMode = ListViewSelectionMode.None, MaxHeight = 130 };
        var qr = new Image { MaxHeight = 230, HorizontalAlignment = HorizontalAlignment.Left };
        var fields = new List<Func<string>>();
        JsonElement[] catalog = [], visible = [];
        JsonElement? definition = null;
        ulong? ticket = null;
        string id = "", extension = "txt";
        int version = 0, load = 0;
        bool modified = false;
        var copy = ActionButton("Copy", () => CopyAsync(output.Text));
        var save = ActionButton("Export", () => Export(false));
        var png = ActionButton("Export PNG", () => Export(true));
        unsavedChecks.Add(() => modified && (first.Text.Length != 0 || second.Text.Length != 0));
        void Reset()
        {
            ++version;
            feedback.Text = output.Text = "";
            ticket = null;
            copy.IsEnabled = save.IsEnabled = false;
            png.Visibility = Visibility.Collapsed;
            colors.Items.Clear();
            qr.Source = null;
        }
        async Task Export(bool raster)
        {
            if (ticket is not ulong current) throw new InvalidOperationException("Run a tool first.");
            await ExportAsync(id, raster ? "png" : extension, (folder, filename) =>
                CallAsync(new { op = "dev.export", ticket = current, png = raster, folder, filename, confirmed = true }));
        }
        void Filter()
        {
            var parts = query.Text.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
            visible = catalog.Where(item => (group.SelectedIndex <= 0 || item.GetProperty("group").ToString() == Picked(group))
                && parts.All(part => new[] { "name", "help", "group", "tags" }.Any(key =>
                    item.GetProperty(key).ToString().Contains(part, StringComparison.CurrentCultureIgnoreCase)))).ToArray();
            menu.ItemsSource = visible.Select(item => item.GetProperty("name").ToString()).ToArray();
            bool empty = visible.Length == 0 && catalog.Length > 0;
            count.Text = empty ? "No matches in this group. Try a shorter search or another group."
                : $"{visible.Length} of {catalog.Length} tools";
            reset.Visibility = ShowIf(empty);
        }
        async Task Choose()
        {
            if (menu.SelectedIndex < 0 || menu.SelectedIndex >= visible.Length) return;
            var item = visible[menu.SelectedIndex];
            string next = item.GetProperty("id").ToString();
            int request = ++load;
            var data = await CallAsync(new { op = "dev.definition", id = next });
            if (request != load) return;
            id = next;
            definition = data;
            current.Text = data.GetProperty("name").ToString();
            help.Text = data.GetProperty("help").ToString();
            raw.Visibility = ShowIf(data.GetProperty("file").GetBoolean());
            raw.IsChecked = false;
            first.IsEnabled = true;
            first.Visibility = ShowIf(data.GetProperty("text").GetBoolean());
            second.Header = data.GetProperty("pair").ToString();
            second.Visibility = ShowIf(data.GetProperty("pair").ValueKind != JsonValueKind.Null);
            parameters.Children.Clear();
            fields.Clear();
            foreach (var field in data.GetProperty("fields").EnumerateArray())
            {
                string name = field.GetProperty("name").ToString();
                if (field.GetProperty("kind").ToString() == "choice")
                {
                    var picker = Choice(name, field.GetProperty("values").EnumerateArray().Select(v => v.ToString()).ToArray());
                    fields.Add(() => Picked(picker));
                    picker.SelectionChanged += (_, _) => Reset();
                    parameters.Children.Add(picker);
                }
                else if (field.GetProperty("kind").ToString() == "flag")
                {
                    var check = new CheckBox { Content = name, IsChecked = field.GetProperty("value").GetBoolean() };
                    fields.Add(() => check.IsChecked == true ? "true" : "false");
                    check.Click += (_, _) => Reset();
                    parameters.Children.Add(check);
                }
                else
                {
                    var text = new TextBox
                    {
                        Header = name, MaxLength = 2048, AcceptsReturn = true, Text = field.GetProperty("value").ToString(),
                        IsSpellCheckEnabled = false, IsTextPredictionEnabled = false, MaxHeight = 140
                    };
                    fields.Add(() => text.Text.ReplaceLineEndings("\n"));
                    text.TextChanging += (_, _) => Reset();
                    parameters.Children.Add(text);
                }
            }
            Reset();
        }
        async Task Run()
        {
            if (definition == null) throw new InvalidOperationException("Choose a tool first.");
            bool useFile = raw.IsChecked == true;
            string[] paths = useFile ? Selection("devtools").Paths : [];
            Reset();
            int request = version;
            feedback.Text = "Computing…";
            var result = await CallAsync(new
            {
                op = "dev.run", requested = true, id, options = fields.Select(value => value()).ToArray(),
                text = first.Visibility == Visibility.Visible ? first.Text : "",
                second = second.Visibility == Visibility.Visible ? second.Text : "", paths, useFile
            });
            if (version != request) return;
            bool truncated = result.GetProperty("truncated").GetBoolean();
            bool binary = result.GetProperty("binary").GetBoolean();
            extension = result.GetProperty("extension").ToString();
            ticket = result.GetProperty("ticket").GetUInt64();
            string text = result.GetProperty("text").ToString();
            output.Text = text.Replace("\0", "␀");
            feedback.Text = $"{result.GetProperty("size").GetUInt64():N0} bytes   ·   .{extension}" +
                (binary ? "   ·   Binary result: export to save" : truncated ? "   ·   Preview truncated. Export for the full result." : "");
            copy.IsEnabled = !truncated && !binary && text.Length != 0 && !text.Contains('\0');
            save.IsEnabled = true;
            foreach (var swatch in result.GetProperty("colors").EnumerateArray())
            {
                int[] rgba = Coordinates(swatch);
                string hex = $"#{rgba[0]:X2}{rgba[1]:X2}{rgba[2]:X2}{rgba[3]:X2}";
                var chip = new Border
                {
                    Width = 90, Height = 35, CornerRadius = new CornerRadius(5),
                    Background = new SolidColorBrush(Color.FromArgb((byte)rgba[3], (byte)rgba[0], (byte)rgba[1], (byte)rgba[2]))
                };
                colors.Items.Add(Stack(chip, Caption(hex)));
            }
            if (result.GetProperty("png").GetString() is string bitmap)
            {
                var rendered = await BitmapAsync(bitmap);
                if (version != request) return;
                qr.Source = rendered;
                png.Visibility = Visibility.Visible;
            }
        }
        var filePicker = InputPicker("devtools", "Select one file for text import or raw-byte tools.", Reset);
        var read = ActionButton("Read as text", async () =>
        {
            int prior = version;
            var text = await CallAsync(new { op = "dev.read", paths = Selection("devtools").Paths });
            if (version != prior || first.Text.Length > 0 && !await ConfirmAsync("Replace input?", "Unsaved input will be lost.", "Replace")) return;
            raw.IsChecked = false;
            first.IsEnabled = true;
            first.Text = text.ToString();
        });
        var example = ActionButton("Use sample", async () =>
        {
            if (definition is not JsonElement data) throw new InvalidOperationException("Select a tool.");
            if ((first.Text != "" || second.Text != "") && !await ConfirmAsync("Replace inputs?", "Both text inputs will be replaced with this tool’s example.", "Replace")) return;
            raw.IsChecked = false;
            first.IsEnabled = true;
            first.Text = data.GetProperty("sample").ToString();
            second.Text = data.GetProperty("sample2").ToString();
            modified = false;
        });
        var clear = ActionButton("Clear", async () =>
        {
            if (modified && !await ConfirmAsync("Clear both inputs?", "The result will be discarded too.", "Clear")) return;
            first.Text = second.Text = "";
            modified = false;
            Reset();
            await CallAsync(new { op = "dev.clear" });
        });
        foreach (var field in new[] { first, second }) field.TextChanging += (_, _) => { modified = true; Reset(); };
        raw.Click += (_, _) => { first.IsEnabled = raw.IsChecked != true; Reset(); };
        query.TextChanged += (_, _) => Filter();
        group.SelectionChanged += (_, _) => Filter();
        menu.SelectionChanged += async (_, _) => await GuardAsync(Choose);
        var sidebar = Card(Stack(query, group, count, reset, menu));
        var view = Stack(Card(Stack(current, help, parameters)), filePicker, Card(Stack(read, raw, first, second,
            Bar(ActionButton("Run", () => WhileBusyAsync(Run), true), example, clear))),
            Card(Stack(feedback, colors, qr, output, Bar(copy, save, png))));
        var layout = ListWorkspace(sidebar, menu, view, 700, .53);
        layout.Loaded += async (_, _) =>
        {
            if (catalog.Length != 0) return;
            await GuardAsync(async () =>
            {
                catalog = (await CallAsync(new { op = "dev.catalog" })).EnumerateArray().ToArray();
                group.ItemsSource = catalog.Select(item => item.GetProperty("group").ToString()).Distinct().Prepend("All").ToArray();
                group.SelectedIndex = 0;
                Filter();
                if (visible.Length != 0) menu.SelectedIndex = 0;
            });
        };
        Reset();
        return layout;
    }
}
