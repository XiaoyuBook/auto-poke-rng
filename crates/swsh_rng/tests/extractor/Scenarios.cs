using System.Text.Json;
using System.Text.Json.Serialization;

namespace SwshVectors;

// scenarios.json 的形状。字段全部必填，多出来的字段报错。

internal sealed record ScenarioFile
{
    public required int Format { get; init; }
    public required PrngGroup Prng { get; init; }
    public required JumpGroup Jump { get; init; }
    public required StateGroup SeedFinder { get; init; }
    public required ReidentifyCase[] Reidentify { get; init; }
    public required MenuCloseGroup MenuClose { get; init; }
    public required TimelineCase[] MenuTimeline { get; init; }
    public required EnvironmentGroup Environment { get; init; }
    public required OverworldCase[] Overworld { get; init; }
    public required LotoCase[] Loto { get; init; }
    public required CramomaticCase[] Cramomatic { get; init; }

    public static ScenarioFile Parse(byte[] json)
    {
        var options = new JsonSerializerOptions
        {
            PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
            UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow,
        };
        var file = JsonSerializer.Deserialize<ScenarioFile>(json, options)
            ?? throw new InvalidDataException("场景清单是空的");
        if (file.Format != 1) throw new InvalidDataException($"不认识的场景清单版本 {file.Format}");
        return file;
    }
}

// 状态写成两个 16 位十六进制数：[s0, s1]。

internal sealed record PrngGroup
{
    public required string[][] States { get; init; }
    public required int Length { get; init; }
    public required uint[] Bounds { get; init; }
    public required int SamplesPerBound { get; init; }
}

internal sealed record JumpGroup
{
    public required string[][] States { get; init; }
    public required string[] Steps { get; init; }
}

internal sealed record StateGroup
{
    public required string[][] States { get; init; }
}

internal sealed record ReidentifyCase
{
    public required string Name { get; init; }
    public required string[] State { get; init; }
    public required int Length { get; init; }
    public required int Offset { get; init; }
    public required int PatternLength { get; init; }
    /// <summary>为假时是上游已知的瑕疵，本项目的结果应当与它不同。</summary>
    public required bool Agrees { get; init; }
}

internal sealed record MenuCloseGroup
{
    public required string[][] States { get; init; }
    public required uint MaxNpcs { get; init; }
}

internal sealed record TimelineCase
{
    public required string Name { get; init; }
    public required string[] State { get; init; }
    public required string Start { get; init; }
    public required string End { get; init; }
    public required uint Npcs { get; init; }
    public required bool Holding { get; init; }
    public required string Weather { get; init; }
}

internal sealed record EnvironmentGroup
{
    public required string[][] States { get; init; }
    public required uint[] Counts { get; init; }
}

internal sealed record MenuCloseSetup
{
    public required uint Npcs { get; init; }
    public required bool Holding { get; init; }
}

/// <summary>由玩家标定的两段雨点。其余几段由天气和是否飞入区域决定。</summary>
internal sealed record RainSetup
{
    public required uint AreaLoad { get; init; }
    public required uint Encounter { get; init; }
}

internal sealed record FlySetup
{
    public required uint AreaLoad { get; init; }
    public required uint Npcs { get; init; }
}

internal sealed record FilterSetup
{
    public required string? Species { get; init; }
    public required string[] Aura { get; init; }
    public required string? Nature { get; init; }
    public required bool RareEc { get; init; }
    public required string[] Shiny { get; init; }
    public required string[] Scale { get; init; }
    public required string[] Mark { get; init; }
    public required uint[] MinIvs { get; init; }
    public required uint[] MaxIvs { get; init; }
    public required string[] IvMode { get; init; }
    public required int MaxStep { get; init; }
}

internal sealed record OverworldCase
{
    public required string Name { get; init; }
    public required string Kind { get; init; }
    public required string Game { get; init; }
    public required string Area { get; init; }
    public required string Weather { get; init; }
    /// <summary>定点遭遇的目标，其余三类为空。</summary>
    public required string? Species { get; init; }
    public required string[] State { get; init; }
    /// <summary>先从 State 前进这么多步，再从第 0 帧开始生成。</summary>
    public required ulong Origin { get; init; }
    public required string Lead { get; init; }
    public required uint Tid { get; init; }
    public required uint Sid { get; init; }
    public required bool ShinyCharm { get; init; }
    public required bool MarkCharm { get; init; }
    public required int Kos { get; init; }
    public required string?[] DexRec { get; init; }
    public required MenuCloseSetup? MenuClose { get; init; }
    public required RainSetup? Rain { get; init; }
    public required FlySetup? Fly { get; init; }
    public required FilterSetup? Filter { get; init; }
    /// <summary>最后一帧，含。</summary>
    public required ulong Last { get; init; }
    /// <summary>列名到取值：结果里每个取值都至少要出现一次，否则这个场景没有盖住想盖的分支。</summary>
    public required Dictionary<string, string[]> Expect { get; init; }
}

internal sealed record LotoCase
{
    public required string Name { get; init; }
    public required string[] State { get; init; }
    public required string Weather { get; init; }
    public required MenuCloseSetup? MenuClose { get; init; }
    public required string[] Ids { get; init; }
    public required ulong Last { get; init; }
}

internal sealed record CramomaticCase
{
    public required string Name { get; init; }
    public required string[] State { get; init; }
    public required string Weather { get; init; }
    public required MenuCloseSetup? MenuClose { get; init; }
    public required string[] Inputs { get; init; }
    public required ulong Last { get; init; }
}
