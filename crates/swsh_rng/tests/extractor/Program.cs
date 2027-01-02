using System.Diagnostics;
using System.Globalization;
using System.Reflection;
using System.Text;

namespace SwshVectors;

/// <summary>
/// 值得注意但不妨碍导出的问题。上游的输出本身就是要的东西，所以照常写文件，最后以退出码 2 提醒。
/// </summary>
internal static class Report
{
    public static List<string> Problems { get; } = [];

    public static void Problem(string message) => Problems.Add(message);
}

internal static class Program
{
    /// <summary>输出格式或取样规则变了就加一。</summary>
    private const int ExtractorVersion = 1;
    private const string OwoowCommit = "dad88243af75c28301bea4920e789f399d23f3ce";

    private static int Main(string[] args)
    {
        // 上游的推进数带千分位，写法随系统区域变化。生成器在线程池里运行，所以要设成各线程的缺省值。
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.DefaultThreadCurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.DefaultThreadCurrentUICulture = CultureInfo.InvariantCulture;
        Console.OutputEncoding = Encoding.UTF8;
        if (args.Length != 3)
        {
            Console.Error.WriteLine("用法：dotnet run -c Release -- <scenarios.json> <owoow 检出目录> <输出目录>");
            return 1;
        }
        try
        {
            Run(args[0], args[1], args[2]);
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"失败，没有写出完整结果：{error}");
            return 1;
        }
        foreach (var problem in Report.Problems) Console.Error.WriteLine($"问题：{problem}");
        Console.WriteLine(Report.Problems.Count == 0 ? "全部完成。" : "文件已写出，但有上面的问题，请一并反馈。");
        return Report.Problems.Count == 0 ? 0 : 2;
    }

    private static void Run(string scenarioPath, string owoow, string output)
    {
        CheckOwoow(owoow);
        var scenarioBytes = File.ReadAllBytes(scenarioPath);
        var scenarios = ScenarioFile.Parse(scenarioBytes);

        Dictionary<string, List<Table>> files = new()
        {
            ["owoow-prng.json"] = [.. Basics.Prng(scenarios.Prng), .. Basics.Jump(scenarios.Jump)],
            ["owoow-seed.json"] = Basics.Seed(scenarios.SeedFinder, scenarios.Reidentify),
            ["owoow-approach.json"] =
            [
                .. Basics.MenuCloses(scenarios.MenuClose, scenarios.MenuTimeline),
                .. Basics.Environments(scenarios.Environment),
            ],
            ["owoow-encounters.json"] = Basics.Encounter(),
        };
        foreach (var item in scenarios.Overworld)
        {
            // 开了筛选的单独放一份，其余按类型分。
            var file = $"owoow-{(item.Filter is null ? item.Kind : "filters")}.json";
            if (!files.TryGetValue(file, out var tables)) files[file] = tables = [];
            tables.Add(Frames.Wild(item));
        }
        files["owoow-items.json"] =
            [.. scenarios.Loto.Select(Frames.Loto), .. scenarios.Cramomatic.Select(Frames.Cram)];

        List<Table> all = [.. files.Values.SelectMany(tables => tables)];
        if (all.DistinctBy(table => table.Name).Count() != all.Count)
        {
            throw new InvalidDataException("场景重名");
        }
        SelfCheck.Run(all);

        // 全部算完才写，中途失败不会留下一半新一半旧的文件。
        Directory.CreateDirectory(output);
        SortedDictionary<string, string> hashes = new(StringComparer.Ordinal);
        foreach (var (name, tables) in files)
        {
            var bytes = Text.Json(tables);
            File.WriteAllBytes(Path.Combine(output, name), bytes);
            hashes[name] = Text.Digest(bytes);
            Console.WriteLine($"{name}：{tables.Count} 组，{bytes.Length:N0} 字节");
        }
        var manifest = new
        {
            ExtractorVersion,
            OwoowCommit,
            PkhexCore = InformationalVersion(typeof(PKHeX.Core.Xoroshiro128Plus).Assembly),
            DotnetSdk = typeof(Program).Assembly.GetCustomAttributes<AssemblyMetadataAttribute>()
                .FirstOrDefault(data => data.Key == "DotnetSdk")?.Value ?? "未知",
            DotnetRuntime = System.Environment.Version.ToString(),
            ScenariosSha256 = Text.Digest(scenarioBytes),
            Files = hashes,
            Report.Problems,
        };
        File.WriteAllBytes(Path.Combine(output, "owoow-manifest.json"), Text.Json(manifest));
    }

    /// <summary>NuGet 包的版本号，后面通常带有构建它的提交号。</summary>
    private static string InformationalVersion(Assembly assembly) =>
        assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion ?? "未知";

    private static void CheckOwoow(string directory)
    {
        var commit = Git(directory, "rev-parse", "HEAD");
        if (commit != OwoowCommit) throw new InvalidDataException($"owoow 应检出 {OwoowCommit}，现在是 {commit}");
        var changes = Git(directory, "status", "--porcelain", "--untracked-files=no");
        if (changes.Length != 0) throw new InvalidDataException($"owoow 的源码被改过：\n{changes}");
    }

    private static string Git(string directory, params string[] arguments)
    {
        var start = new ProcessStartInfo("git") { RedirectStandardOutput = true };
        start.ArgumentList.Add("-C");
        start.ArgumentList.Add(directory);
        foreach (var argument in arguments) start.ArgumentList.Add(argument);
        using var process = Process.Start(start) ?? throw new InvalidOperationException("无法启动 git");
        var text = process.StandardOutput.ReadToEnd();
        process.WaitForExit();
        return process.ExitCode == 0 ? text.Trim() : throw new InvalidOperationException("git 命令失败");
    }
}
