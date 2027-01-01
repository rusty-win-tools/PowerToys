using System.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record Draft(string Text, int Case, int Spaces, int Order, bool SkipBlank, bool Unique, bool IgnoreCase);
    private readonly TextBox source = Editor("Source", "Type or paste up to 32 KiB of text");
    private readonly TextBox preview = Editor("Live result", "Choose steps to preview your changes", true);
    private readonly TextBlock sourceStats = Caption("32 KiB UTF-8 limit");
    private readonly TextBlock resultStats = Caption("");
    private readonly ComboBox casing = Choice("Case", "Keep case", "UPPERCASE", "lowercase", "Title Case");
    private readonly ComboBox spaces = Choice("Whitespace", "Keep spacing", "Trim each line", "Single spaces");
    private readonly ComboBox order = Choice("Order", "Keep order", "Sort A → Z", "Sort Z → A", "Reverse lines");
    private readonly CheckBox skipBlank = new() { Content = "Skip blanks" }, unique = new() { Content = "Unique lines" },
        ignoreCase = new() { Content = "Ignore case" }, crlf = new() { Content = "Copy CRLF" };
    private readonly Button replace = new() { Content = "Use result as source", IsEnabled = false };
    private readonly Button undo = new() { Content = "Undo replacement", IsEnabled = false };
    private readonly DispatcherTimer benchDelay = new() { Interval = TimeSpan.FromMilliseconds(140) };
    private int benchVersion;
    private string result = "";
    private Draft? backup;

    private static TextBox Editor(string name, string hint, bool readOnly = false) => new()
    {
        Header = name, PlaceholderText = hint, IsReadOnly = readOnly, Height = 250,
        FontFamily = new FontFamily("Consolas"), TextWrapping = TextWrapping.Wrap, AcceptsReturn = true,
        IsSpellCheckEnabled = false, IsTextPredictionEnabled = false
    };

    private static ComboBox Choice(string header, params string[] choices) =>
        new() { Header = header, ItemsSource = choices, SelectedIndex = 0, HorizontalAlignment = HorizontalAlignment.Stretch };

    private void BuildBench()
    {
        var steps = Card(Stack(Columns(casing, spaces, order), Bar(skipBlank, unique, ignoreCase, crlf)));
        var texts = RustyUi.Pair(Card(Stack(source, sourceStats)), Card(Stack(preview, resultStats)), 610);
        var actions = Bar(replace, undo, LocalButton("Clear", () => ReplaceSource("")));
        var commands = Bar(LocalButton("Reset steps", () => SetSteps(null)), ActionButton("Copy result", CopyResultAsync, true));
        var bench = Stack(steps, texts, actions,
            Note("Ctrl+Enter copies with LF line endings unless Copy CRLF is checked. Ignore case applies to sorting and duplicates. Unique lines keeps the first match."));
        AddTool(2, new ScrollViewer { Content = bench }, commands);
        source.BeforeTextChanging += (_, e) =>
        {
            if (Encoding.UTF8.GetByteCount(e.NewText) <= 32 * 1024) return;
            e.Cancel = true;
            Notify("Edit refused. Use at most 32 KiB of UTF-8 text.", InfoBarSeverity.Warning);
        };
        source.TextChanged += (_, _) => QueueBench();
        foreach (var box in new[] { casing, spaces, order }) box.SelectionChanged += (_, _) => QueueBench();
        foreach (var option in new[] { skipBlank, unique, ignoreCase }) option.Click += (_, _) => QueueBench();
        replace.Click += (_, _) => ReplaceSource(result);
        undo.Click += (_, _) =>
        {
            if (backup is not Draft prior) return;
            source.Text = prior.Text;
            SetSteps(prior);
            backup = null;
            undo.IsEnabled = false;
        };
        benchDelay.Tick += async (_, _) => await GuardAsync(RefreshBenchAsync);
        AddAccelerator(VirtualKey.Enter, VirtualKeyModifiers.Control, async () =>
        {
            if (hostIndex == 3) await GuardAsync(CopyResultAsync);
        });
        QueueBench();
    }

    private void SetSteps(Draft? draft)
    {
        casing.SelectedIndex = draft?.Case ?? 0;
        spaces.SelectedIndex = draft?.Spaces ?? 0;
        order.SelectedIndex = draft?.Order ?? 0;
        skipBlank.IsChecked = draft?.SkipBlank ?? false;
        unique.IsChecked = draft?.Unique ?? false;
        ignoreCase.IsChecked = draft?.IgnoreCase ?? false;
        QueueBench();
    }

    private void ReplaceSource(string text)
    {
        if (text == source.Text) return;
        if (Encoding.UTF8.GetByteCount(text) > 32 * 1024)
        {
            Notify("Result exceeds 32 KiB. Use Copy result instead.");
            return;
        }
        backup = new Draft(source.Text, casing.SelectedIndex, spaces.SelectedIndex, order.SelectedIndex,
            skipBlank.IsChecked == true, unique.IsChecked == true, ignoreCase.IsChecked == true);
        undo.IsEnabled = true;
        source.Text = text;
        if (text.Length > 0) SetSteps(null);
    }

    private void QueueBench()
    {
        ++benchVersion;
        benchDelay.Stop();
        ignoreCase.IsEnabled = unique.IsChecked == true || order.SelectedIndex is 1 or 2;
        result = preview.Text = "";
        replace.IsEnabled = false;
        sourceStats.Text = "32 KiB UTF-8 limit";
        resultStats.Text = source.Text.Length == 0 ? "Text stays in this session." : "Updating…";
        if (source.Text.Length > 0) benchDelay.Start();
    }

    private async Task RefreshBenchAsync()
    {
        benchDelay.Stop();
        if (source.Text.Length == 0) return;
        int version = ++benchVersion;
        var recipe = new
        {
            @case = new[] { "keep", "upper", "lower", "title" }[casing.SelectedIndex],
            spaces = new[] { "keep", "trim", "collapse" }[spaces.SelectedIndex],
            order = new[] { "keep", "ascending", "descending", "reverse" }[order.SelectedIndex],
            skip_blank = skipBlank.IsChecked == true, unique = unique.IsChecked == true,
            ignore_case = ignoreCase.IsEnabled && ignoreCase.IsChecked == true
        };
        var data = await CallAsync(new { op = "bench", input = source.Text, recipe });
        if (version != benchVersion) return;
        result = data.GetProperty("text").ToString();
        preview.Text = result;
        sourceStats.Text = data.GetProperty("input").ToString();
        resultStats.Text = result.Length == 0 ? "Empty result. Change the steps." : data.GetProperty("output").ToString();
        replace.IsEnabled = result.Length != 0 && source.Text.ReplaceLineEndings("\n") != result;
    }

    private async Task CopyResultAsync()
    {
        if (result.Length == 0 && source.Text.Length != 0) await RefreshBenchAsync();
        await CopyAsync(crlf.IsChecked == true ? result.Replace("\n", "\r\n") : result);
    }

    private static readonly (string Name, string Characters)[] Symbols =
    [
        ("A", "àáâäãåāăąǎæÀÁÂÄÃÅĀĂĄǍÆ"), ("C", "çćĉċčÇĆĈĊČ"), ("D", "ďđðĎĐÐ"),
        ("E", "éèêëēĕėęěÉÈÊËĒĔĖĘĚ"), ("G H", "ĝğġģĥħĜĞĠĢĤĦ"), ("I J", "íìîïĩīĭįıĵÍÌÎÏĨĪĬĮİĴ"),
        ("K L", "ķĺļľŀłĶĹĻĽĿŁ"), ("N", "ñńņňÑŃŅŇ"), ("O", "óòôöõøōŏőœÓÒÔÖÕØŌŎŐŒ"),
        ("R", "ŕŗřŔŖŘ"), ("S", "ßśŝşšŚŜŞŠẞ"), ("T", "ţťŧþŢŤŦÞ"), ("U", "úùûüũūŭůűųÚÙÛÜŨŪŬŮŰŲ"),
        ("W Y Z", "ŵýÿŷźżžŴÝŸŶŹŻŽ"), ("Arrows", "←→↑↓↔↕⇐⇒⇑⇓⇔↖↗↘↙"),
        ("Math", "±×÷≈≠≤≥∞∑√∫µπ∆°‰½¼¾²³"), ("Currency", "€£¥¢₹₩₽₿฿₺"),
        ("Punctuation", "‘’“”«»–—…•·¡¿§©®™†‡¶")
    ];
    private readonly TextBox symbolQuery = SearchBox("Find a base letter, group or symbol");
    private readonly TextBox phrase = new() { Header = "Phrase", MaxLength = 4096, IsSpellCheckEnabled = false, IsTextPredictionEnabled = false };
    private readonly GridView characters = new() { SelectionMode = ListViewSelectionMode.None };
    private readonly TextBlock symbolCount = Note("");
    private readonly List<char> recent = [];

    private void BuildAccents()
    {
        var clear = LocalButton("Clear", () => phrase.Text = "");
        var copy = ActionButton("Copy phrase", () => CopyAsync(phrase.Text), true);
        var actions = Bar(copy, clear);
        actions.VerticalAlignment = VerticalAlignment.Bottom;
        var header = Stack(Card(Stack(RustyUi.Pair(phrase, actions, 565, 1.8),
            Note("Choose a symbol to copy it and append it to your phrase. Recent symbols last only for this session."))), symbolQuery, symbolCount);
        AutomationProperties.SetName(characters, "Accented letters and symbols");
        symbolQuery.TextChanged += (_, _) => ShowSymbols();
        AddTool(4, Below(header, characters), show: () => { ShowSymbols(); return Task.CompletedTask; });
    }

    private void ShowSymbols()
    {
        characters.Items.Clear();
        string query = symbolQuery.Text.Trim();
        foreach (var (group, chars) in Symbols.Prepend(("Recent", new string(recent.ToArray()))))
        {
            foreach (char character in chars)
            {
                string code = $"U+{(int)character:X4}";
                if (!group.Contains(query, StringComparison.CurrentCultureIgnoreCase)
                    && !character.ToString().Equals(query, StringComparison.CurrentCultureIgnoreCase)
                    && !code.Contains(query, StringComparison.OrdinalIgnoreCase)) continue;
                var button = ActionButton(character.ToString(), async () =>
                {
                    if (phrase.Text.Length == phrase.MaxLength)
                    {
                        Notify("Phrase limit reached. Remove some characters first.");
                        return;
                    }
                    phrase.Text += character;
                    recent.Remove(character);
                    recent.Insert(0, character);
                    if (recent.Count > 14) recent.RemoveAt(14);
                    await CopyAsync(character.ToString());
                });
                button.Width = 48;
                button.Height = 46;
                button.FontSize = 21;
                string label = $"{group} · {character} · {code}";
                ToolTipService.SetToolTip(button, label);
                AutomationProperties.SetName(button, label);
                characters.Items.Add(button);
            }
        }
        symbolCount.Text = characters.Items.Count == 0 ? "No symbols found. Try a base letter, “Math” or a Unicode code such as U+03C0."
            : $"{characters.Items.Count} choices   ·   Search “Recent” for your last picks";
    }

    private static readonly (string Group, string Keys, string Task)[] Guide =
    [
        ("Window", "Win + Left / Right", "Snap a window to one side"),
        ("Window", "Win + Shift + Left / Right", "Move to another monitor"),
        ("Window", "Win + Z", "Open snap layouts in Windows 11"),
        ("Window", "Alt + Tab", "Switch applications"),
        ("Window", "Alt + Space", "Open the window menu"),
        ("Desktop", "Win + Tab", "Open Task View"),
        ("Desktop", "Win + Ctrl + D", "Create a virtual desktop"),
        ("Desktop", "Win + Ctrl + Left / Right", "Switch virtual desktops"),
        ("Desktop", "Win + Ctrl + F4", "Close the current virtual desktop"),
        ("Desktop", "Win + D", "Show or restore the desktop"),
        ("Desktop", "Win + P", "Choose a projection mode"),
        ("Files", "Win + E", "Open File Explorer"),
        ("Files", "Ctrl + Shift + N", "Create a folder"),
        ("Files", "Alt + Enter", "Show properties"),
        ("Files", "Alt + Up", "Go up a folder"),
        ("Files", "Alt + P", "Toggle the preview pane"),
        ("Files", "F2", "Rename the selected item"),
        ("Files", "Ctrl + L", "Edit the address bar"),
        ("Files", "Ctrl + Shift + C", "Copy a path in Windows 11"),
        ("Input", "Win + V", "Show Windows clipboard history"),
        ("Input", "Win + .", "Open symbols and emoji"),
        ("Input", "Win + H", "Open voice typing"),
        ("Input", "Win + Space", "Change keyboard language"),
        ("Screen", "Win + Shift + S", "Take a snip"),
        ("Screen", "Win + Plus", "Open Magnifier"),
        ("Screen", "Win + Esc", "Close Magnifier"),
        ("Screen", "Win + Ctrl + Enter", "Toggle Narrator"),
        ("System", "Win + I", "Open Settings"),
        ("System", "Win + L", "Lock this PC"),
        ("System", "Ctrl + Shift + Esc", "Open Task Manager"),
        ("System", "Win + R", "Open Run"),
        ("Power Toys", "Ctrl + K", "Search the toolbox"),
        ("Power Toys", "Ctrl + 1 through 9", "Open the toolbox or one of the first eight tools"),
        ("Power Toys", "Ctrl + B", "Toggle the sidebar"),
        ("Power Toys", "Ctrl + Alt + J", "Open Worksets and guide"),
        ("Power Toys", "F5", "Refresh the Window board"),
        ("Power Toys", "F8", "Pick ink in Pixel mixer or mark A in Point ruler"),
        ("Power Toys", "F9", "Mark B in Point ruler"),
        ("Power Toys", "Ctrl + Enter", "Copy the Text bench result")
    ];
    private readonly TextBox shortcutQuery = SearchBox("Search by task, category or key   ·   Ctrl+F");
    private readonly StackPanel shortcutRows = new() { Spacing = 6 };
    private readonly TextBlock shortcutCount = Note("");
    private string shortcutList = "";

    private void BuildGuide()
    {
        shortcutQuery.TextChanged += (_, _) => ShowShortcuts();
        AddTool(5, Below(Stack(shortcutQuery, shortcutCount), new ScrollViewer { Content = shortcutRows }),
            ActionButton("Copy list", () => CopyAsync(shortcutList)), () => { ShowShortcuts(); return Task.CompletedTask; });
    }

    private void ShowShortcuts()
    {
        shortcutRows.Children.Clear();
        var keywords = shortcutQuery.Text.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
        var items = Guide.Where(g => keywords.All(term =>
            $"{g.Group} {g.Keys} {g.Task}".Contains(term, StringComparison.CurrentCultureIgnoreCase))).ToArray();
        shortcutList = string.Join("\r\n", items.Select(g => $"{g.Group}\t{g.Keys}\t{g.Task}"));
        shortcutCount.Text = $"{items.Length} of {Guide.Length} shortcuts   ·   Copy as text without running a shortcut";
        if (items.Length == 0)
        {
            shortcutRows.Children.Add(RustyUi.Empty("\uE765", "No matching shortcuts", "Try a key or task, such as “Win” or “snap”."));
            shortcutRows.Children.Add(LocalButton("Clear search", () => { shortcutQuery.Text = ""; shortcutQuery.Focus(FocusState.Keyboard); }));
            return;
        }
        foreach (var (group, keys, task) in items)
        {
            var copy = IconButton("\uE8C8", $"Copy {keys}");
            copy.Click += async (_, _) => await GuardAsync(() => CopyAsync(keys));
            var shortcut = Body(keys);
            shortcut.Foreground = Accent;
            shortcut.VerticalAlignment = VerticalAlignment.Center;
            var description = Stack(Body(task), Caption(group));
            description.Spacing = 2;
            shortcutRows.Children.Add(RustyUi.Inset(WithActions(RustyUi.Pair(shortcut, description, 400, .72), copy)));
        }
    }
}
