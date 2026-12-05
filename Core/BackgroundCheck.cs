using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;

internal static class BackgroundCheck
{
    internal enum Origin { Stopped, Managed, External, Unknown }
    private static readonly string Marker = Path.Combine(Paths.Root, "zapret-process.txt");

    private static string Identity(Process p)
    {
        return p.Id + "/" + p.StartTime.ToUniversalTime().Ticks;
    }

    internal static void Remember(Process p, Component c = Component.Zapret)
    {
        Disk.Write(c == Component.Zapret ? Marker : Path.Combine(Paths.Root, "tg-process.txt"), Disk.Utf8.GetBytes(Identity(p)));
    }

    internal static void StopOwned(Component c)
    {
        string path = c == Component.Zapret ? Marker : Path.Combine(Paths.Root, "tg-process.txt");
        if (!File.Exists(path)) return;
        string identity = File.ReadAllText(path);
        int pid;
        if (!int.TryParse(identity.Split('/')[0], out pid)) return;
        Process process;
        try { process = Process.GetProcessById(pid); }
        catch (ArgumentException) { return; }
        using (process)
        {
            try
            {
                if (process.HasExited || Identity(process) != identity || !Processes.Same(process.MainModule.FileName, Paths.Binary(c))) return;
                if (c == Component.Zapret && ZapService.Ours(ZapService.Image) && ZapService.ProcessId() == pid) ZapService.Stop();
                else process.Kill();
                if (!process.WaitForExit(8000)) throw new IOException("Не удалось остановить " + Components.Title(c));
            }
            catch (InvalidOperationException) { if (!process.HasExited) throw; }
        }
    }

    internal static Origin Source()
    {
        var processes = Process.GetProcessesByName("winws").Concat(Process.GetProcessesByName("winws2")).ToArray();
        try
        {
            if (processes.Length == 0) return Origin.Stopped;
            if (processes.Length != 1) return Origin.Unknown;
            var p = processes[0];
            if (!Processes.Same(p.MainModule.FileName, Paths.ZapExe)) return Origin.External;
            if (!File.Exists(Marker)) return Origin.Unknown;
            return File.ReadAllText(Marker) == Identity(p) ? Origin.Managed : Origin.Unknown;
        }
        catch (Exception) { return Origin.Unknown; }
        finally { foreach (var p in processes) p.Dispose(); }
    }

    private static double Score(CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        var probes = new[] { Checks.Urls[0], Checks.Urls[1], "https://store.steampowered.com/" }
            .Select(url => Task.Run(() => FlowProbe.Https(url))).ToArray();
        Task.WaitAll(probes);
        token.ThrowIfCancellationRequested();
        return probes.All(p => p.Result >= 0) ? probes.Average(p => (double)p.Result) : double.PositiveInfinity;
    }

    internal static void Run(CancellationToken token, Action<string> log)
    {
        if (Source() != Origin.Managed || !double.IsInfinity(Score(token))) return;
        if (token.WaitHandle.WaitOne(3000)) token.ThrowIfCancellationRequested();
        if (!double.IsInfinity(Score(token)) || Source() != Origin.Managed) return;
        const Component zap = Component.Zapret;
        string original = Components.Selected(zap);
        bool restore = false;
        double best = double.PositiveInfinity;
        string winner = null;
        try
        {
            foreach (var name in Strategies.Names().Where(n => !Processes.Same(n, original)))
            {
                token.ThrowIfCancellationRequested();
                if (Source() != Origin.Managed) return;
                Components.Stop(zap);
                restore = true;
                if (Source() != Origin.Stopped) return;
                try { Components.Start(zap, name); }
                catch (Exception ex)
                {
                    log(name + " · " + ex.GetBaseException().Message);
                    if (Source() != Origin.Stopped) return;
                    Components.Start(zap, original);
                    continue;
                }
                double first = Score(token);
                if (double.IsInfinity(first)) continue;
                double average = (first + Score(token)) / 2;
                if (average < best) { best = average; winner = name; }
            }
            if (winner == null || Source() != Origin.Managed) return;
            token.ThrowIfCancellationRequested();
            Components.Stop(zap);
            if (Source() != Origin.Stopped) return;
            Components.Start(zap, winner);
            if (double.IsInfinity(Score(token)) || Source() != Origin.Managed) return;
            Disk.Remember(zap.ToString(), winner);
            restore = false;
            log("Автопроверка выбрала " + winner);
        }
        finally
        {
            if (restore)
            {
                if (Source() == Origin.Managed) Components.Stop(zap);
                if (Source() == Origin.Stopped) Components.Start(zap, original);
            }
        }
    }
}
