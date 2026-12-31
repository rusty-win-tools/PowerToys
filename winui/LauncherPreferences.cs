using System.Runtime.InteropServices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly StackPanel recentTools = Stack();
    private readonly StackPanel globalAssignments = Stack();
    private readonly TextBlock launcherState = Body("Global shortcuts are off.");
    private readonly TextBlock historyState = Body("");
    private Dictionary<char, string> shortcutMap = [];
    private ToolboxShortcuts? registeredKeys;
    private bool rememberTools;

    private async Task SetLauncherAsync(object request)
    {
        var data = await CallAsync(request);
        rememberTools = data.GetProperty("remember").GetBoolean();
        historyState.Text = rememberTools ? "Remembering the last 12 tool names only." : "Recent tools are off.";
        recentTools.Children.Clear();
        foreach (var key in Strings(data.GetProperty("recent")))
            recentTools.Children.Add(LocalButton(NamedTool(key).Name, () => GoTo(ToolPage(key))));
        if (registeredKeys != null) return;
        shortcutMap = data.GetProperty("bindings").EnumerateObject().ToDictionary(pair => pair.Name.Single(), pair => pair.Value.ToString());
        globalAssignments.Children.Clear();
        foreach (var (key, tool) in shortcutMap)
        {
            var remove = ActionButton("Remove", async () =>
            {
                if (registeredKeys != null) throw new InvalidOperationException("Turn shortcuts off before editing.");
                await SetLauncherAsync(new { op = "launcher.assign", key = "", tool, requested = true, confirmed = true });
            });
            globalAssignments.Children.Add(Row(Label($"Ctrl+Alt+Shift+{key}"), Body(NamedTool(tool).Name), remove));
        }
        if (shortcutMap.Count == 0) globalAssignments.Children.Add(Body("No shortcuts assigned."));
    }

    private FrameworkElement LauncherPreferences()
    {
        var tool = Choice("Tool", Tools.Select(t => t.Name).ToArray());
        var key = Choice("Ctrl+Alt+Shift +", "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789".Select(c => c.ToString()).ToArray());
        var assign = ActionButton("Save assignment", async () =>
        {
            if (registeredKeys != null) throw new InvalidOperationException("Turn shortcuts off before editing.");
            await SetLauncherAsync(new { op = "launcher.assign", key = Picked(key), tool = Tools[tool.SelectedIndex].Key, requested = true, confirmed = true });
        });
        var enable = ActionButton("Enable for this session…", async () =>
        {
            if (registeredKeys != null) return;
            if (shortcutMap.Count == 0) throw new InvalidOperationException("Assign at least one shortcut first.");
            var assignments = new Dictionary<char, string>(shortcutMap);
            var review = Editor("Shortcuts", "", true);
            review.Height = 165;
            review.Text = string.Join("\r\n", assignments.Select(item => $"Ctrl+Alt+Shift+{item.Key}  →  {NamedTool(item.Value).Name}"));
            string message = assignments.ContainsValue("board")
                ? "The Window board shortcut will pin or unpin the active desktop window immediately. Other shortcuts only open the tool page. Pins are released when closing normally."
                : "These global shortcuts only bring the toolbox forward and open the selected tool. No action is run.";
            if (!await ReviewDialogAsync("Register these global shortcuts?", Stack(review, Body(message)), "Enable once")) return;
            registeredKeys = new ToolboxShortcuts(Hwnd, assignments, (id, foreground) =>
            {
                ulong at = GetTickCount64();
                DispatcherQueue.TryEnqueue(async () => await GuardAsync(async () =>
                {
                    if (hostDialog || hostCheckingClose || registeredKeys == null) return;
                    if (id == "board")
                    {
                        if (boardBusy) return;
                        boardBusy = true;
                        try
                        {
                            var result = await CallAsync(new
                            {
                                op = "foreground_pin", hwnd = foreground.ToInt64(), host = Environment.ProcessId,
                                at, requested = true, confirmed = true
                            });
                            ApplyWindowState(result);
                            FilterWindows();
                        }
                        finally { boardBusy = false; UpdateBoard(); }
                    }
                    else
                    {
                        if (IsIconic(Hwnd)) ShowWindowAsync(Hwnd, 9);
                        SetForegroundWindow(Hwnd);
                        GoTo(ToolPage(id));
                    }
                }));
            });
            launcherState.Text = $"{assignments.Count} global shortcuts on for this session.";
        });
        void Disable()
        {
            registeredKeys?.Dispose();
            registeredKeys = null;
            launcherState.Text = "Global shortcuts are off.";
        }
        cleanup.Add(Disable);
        var history = ActionButton("Toggle recent tools…", async () =>
        {
            bool remember = !rememberTools;
            if (!await ConfirmAsync(remember ? "Remember tool names?" : "Turn recent tools off?",
                remember ? "Save the last twelve tool names in the preview profile. Inputs and tool contents are not included." : "Clear recent tool names and stop saving them.",
                remember ? "Enable" : "Turn off")) return;
            await SetLauncherAsync(new { op = "launcher.recent", requested = true, remember, confirmed = true });
        });
        var clear = ActionButton("Clear recent", async () =>
        {
            if (await ConfirmAsync("Clear recent tools?", "Only the list of tool names will be removed.", "Clear"))
                await SetLauncherAsync(new { op = "launcher.recent", requested = true, remember = rememberTools, confirmed = true });
        });
        return new Expander
        {
            Header = "Recent tools and global shortcuts", HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
            Content = Stack(historyState, Bar(history, clear), recentTools, Heading("Global shortcuts"), launcherState,
                Body("Use a letter or digit for each tool. Saved assignments remain off until explicitly enabled."),
                Columns(tool, key), Bar(assign, enable, LocalButton("Turn off", Disable)), globalAssignments)
        };
    }

    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool IsIconic(nint window);

    private sealed class ToolboxShortcuts : IDisposable
    {
        private const int Base = 0x5400;
        private readonly nint hwnd;
        private readonly Dictionary<int, string> keys = [];
        private readonly Handler handler;
        private readonly Action<string, nint> pressed;
        private delegate nint Handler(nint window, uint message, nuint w, nint l, nuint id, nuint data);

        internal ToolboxShortcuts(nint window, Dictionary<char, string> shortcuts, Action<string, nint> callback)
        {
            hwnd = window;
            handler = OnMessage;
            pressed = callback;
            if (!SetWindowSubclass(hwnd, handler, Base, 0)) throw new InvalidOperationException("Unable to register shortcut events.");
            try
            {
                foreach (var (key, tool) in shortcuts)
                {
                    if (!RegisterHotKey(hwnd, Base + key, 0x4007, key))
                        throw new InvalidOperationException($"Ctrl+Alt+Shift+{key} is unavailable. No shortcuts were enabled.");
                    keys.Add(Base + key, tool);
                }
            }
            catch { Dispose(); throw; }
        }
        private nint OnMessage(nint window, uint message, nuint w, nint l, nuint id, nuint data)
        {
            if (message != 0x0312 || !keys.TryGetValue((int)w, out string? tool)) return DefSubclassProc(window, message, w, l);
            pressed(tool, tool == "board" ? GetForegroundWindow() : 0);
            return 0;
        }
        public void Dispose()
        {
            foreach (int id in keys.Keys) UnregisterHotKey(hwnd, id);
            keys.Clear();
            RemoveWindowSubclass(hwnd, handler, Base);
        }
        [DllImport("user32.dll")] private static extern bool RegisterHotKey(nint window, int id, uint modifiers, uint key);
        [DllImport("user32.dll")] private static extern bool UnregisterHotKey(nint window, int id);
        [DllImport("user32.dll")] private static extern nint GetForegroundWindow();
        [DllImport("comctl32.dll")] private static extern bool SetWindowSubclass(nint window, Handler callback, nuint id, nuint data);
        [DllImport("comctl32.dll")] private static extern bool RemoveWindowSubclass(nint window, Handler callback, nuint id);
        [DllImport("comctl32.dll")] private static extern nint DefSubclassProc(nint window, uint message, nuint w, nint l);
    }
}
