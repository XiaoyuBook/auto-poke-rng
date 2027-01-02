using System.Globalization;
using System.Text.RegularExpressions;
using owoow.Core;
using owoow.Core.Enums;
using owoow.Core.Interfaces;
using owoow.Core.RNG;
using Cramomatic = owoow.Core.RNG.Generators.Item.Cramomatic;
using EncounterTable = owoow.Core.EncounterTable.EncounterTable;
using LotoID = owoow.Core.RNG.Generators.Item.LotoID;
using Nature = PKHeX.Core.Nature;
using Overworld = owoow.Core.RNG.Generators.Overworld;
using RibbonIndex = PKHeX.Core.RibbonIndex;

namespace SwshVectors;

/// <summary>四类旷野生成器和两种道具生成器。上游给界面看的字符串在这里还原成数。</summary>
internal static class Frames
{
    private const string OverworldColumns =
        "advances|jump|s0|s1|motion|step|species|level|shiny_xor|gender|nature|ability|item|ec|pid|ivs|height|mark|brilliant|egg_move";

    /// <summary>上游的旷野生成器满这么多行就停，不提示。</summary>
    private const int UpstreamLimit = 1000;

    public static Table Wild(OverworldCase item)
    {
        var game = Parse<Game>(item.Game);
        var type = item.Kind switch
        {
            "static" => EncounterType.Static,
            "symbol" => EncounterType.Symbol,
            "hidden" => EncounterType.Hidden,
            "fishing" => EncounterType.Fishing,
            _ => throw new InvalidDataException($"{item.Name}：不认识的类型 {item.Kind}"),
        };
        Validate(item, game, type);

        // 属性吸引的子表在建表时按队首特性算好，所以特性要传进来。
        var table = new EncounterTable(game, type, item.Area, item.Weather, item.Lead);
        var (s0, s1) = Text.State(item.State);
        // 旷野生成器不会自己跳到起点，这里先跳好，一律从第 0 帧开始。终点含在内。
        (s0, s1) = Util.XoroshiroJump(s0, s1, item.Origin);
        var config = Config(item);
        var frames = (type switch
        {
            EncounterType.Static => Overworld.Static.Generate(s0, s1, table, 0, item.Last, config),
            EncounterType.Symbol => Overworld.Symbol.Generate(s0, s1, table, 0, item.Last, config),
            EncounterType.Hidden => Overworld.Hidden.Generate(s0, s1, table, 0, item.Last, config),
            _ => Overworld.Fishing.Generate(s0, s1, table, 0, item.Last, config),
        }).GetAwaiter().GetResult();

        if (item.Filter is null && (ulong)frames.Count != item.Last + 1)
        {
            throw new InvalidDataException($"{item.Name}：没有筛选，却只得到 {frames.Count} 帧");
        }
        if (item.Filter is not null && (frames.Count == 0 || frames.Count >= UpstreamLimit))
        {
            throw new InvalidDataException($"{item.Name}：筛出 {frames.Count} 帧，为空或可能被上游截断");
        }
        var rows = frames.Select(frame => Row(frame, type)).ToList();
        CheckExpected(item, rows);
        return Table.Head(item.Name, OverworldColumns, rows);
    }

    /// <summary>无效的区域与天气组合在上游不会当场报错，所以先用它自己的列表核对。</summary>
    private static void Validate(OverworldCase item, Game game, EncounterType type)
    {
        void Require(bool condition, string what)
        {
            if (!condition) throw new InvalidDataException($"{item.Name}：{what}");
        }

        Require(Encounters.GetAreaList(game, type).Contains(item.Area), $"没有区域 {item.Area}");
        Require(Encounters.GetWeatherList(game, type, item.Area).Contains(item.Weather), $"{item.Area} 不会出现 {item.Weather}");
        var species = Encounters.GetSpeciesList(game, type, item.Area, item.Weather);
        Require((item.Species is null) == (type != EncounterType.Static), "只有定点要写目标物种");
        Require(item.Species is null || species.Contains(item.Species), $"表里没有 {item.Species}");
        Require(item.Filter?.Species is null || species.Contains(item.Filter.Species), $"表里没有 {item.Filter?.Species}");
        Require(item.Filter?.Species is null || type != EncounterType.Static, "定点的物种由目标决定，不另外筛选");
        Require(item.Filter is not null || item.Last < UpstreamLimit, "不筛选时一次最多 1000 帧");
        Require(item.DexRec.Length == 4, "图鉴推荐要写四格");
        Require(item.Fly is null || item.Rain is null || item.Rain.Encounter == 0, "飞入区域时遭遇前的雨点为 0");
        Require(item.Fly is not null || item.Rain is null || item.Rain.AreaLoad == 0, "不飞时区域加载的雨点为 0");
    }

    private static GeneratorConfig Config(OverworldCase item)
    {
        var config = new GeneratorConfig
        {
            TargetSpecies = item.Species ?? item.Filter?.Species ?? Encounters.ANY_SPECIES,
            LeadAbility = item.Lead,
            TID = item.Tid,
            SID = item.Sid,
            ShinyRolls = item.ShinyCharm ? 3 : 1,
            MarkRolls = item.MarkCharm ? 3 : 1,
            AuraKOs = item.Kos,
            Weather = Text.Weathers[item.Weather],
            DexRecSlots = [.. item.DexRec.Select(DexRecSlot)],
            ConsiderMenuClose = item.MenuClose is not null,
            MenuCloseNPCs = item.MenuClose?.Npcs ?? 0,
            MenuCloseIsHoldingDirection = item.MenuClose?.Holding ?? false,
            ConsiderRain = item.Rain is not null,
            RainTicksAreaLoad = item.Rain?.AreaLoad ?? 0,
            RainTicksEncounter = item.Rain?.Encounter ?? 0,
            ConsiderFly = item.Fly is not null,
            AreaLoadAdvances = item.Fly?.AreaLoad ?? 0,
            AreaLoadNPCs = item.Fly?.Npcs ?? 0,
            FiltersEnabled = item.Filter is not null,
        };
        if (item.Filter is { } filter)
        {
            config.TargetAura = [.. filter.Aura.Select(Parse<AuraType>)];
            config.TargetNature = filter.Nature is null ? Nature.Random : Parse<Nature>(filter.Nature);
            config.RareEC = filter.RareEc;
            config.TargetShiny = [.. filter.Shiny.Select(Parse<ShinyType>)];
            config.TargetScale = [.. filter.Scale.Select(Parse<ScaleType>)];
            config.TargetMark = [.. filter.Mark.Select(Mark)];
            config.TargetMinIVs = filter.MinIvs;
            config.TargetMaxIVs = filter.MaxIvs;
            config.SearchTypes = [.. filter.IvMode.Select(Parse<IVSearchType>)];
            config.MaxStep = filter.MaxStep;
        }
        return config;
    }

    private static short DexRecSlot(string? species)
    {
        if (species is null) return 0;
        var id = Util.GetDexRecommendation(species);
        return id != 0 ? id : throw new InvalidDataException($"图鉴推荐里没有 {species}");
    }

    /// <summary>证章的键用上游结果里的拼法，“-”是没有证章。时间、天气各有许多种，上游只用一种代表。</summary>
    private static RibbonIndex Mark(string key) => key switch
    {
        "-" => RibbonIndex.MAX_COUNT,
        "Time" => RibbonIndex.MarkLunchtime,
        "Weather" => RibbonIndex.MarkCloudy,
        _ => Parse<RibbonIndex>("Mark" + key),
    };

    private static T Parse<T>(string name) where T : struct, Enum =>
        Enum.TryParse<T>(name, out var value) && Enum.IsDefined(value)
            ? value
            : throw new InvalidDataException($"{typeof(T).Name} 里没有 {name}");

    private static string Row(OverworldFrame frame, EncounterType type)
    {
        var step = type == EncounterType.Hidden ? frame.Step.ToString(CultureInfo.InvariantCulture) : "-";
        var mark = frame.Mark == "None" ? "-" : frame.Mark;
        var brilliant = frame.Brilliant == ' ' ? '-' : frame.Brilliant;
        return string.Join('|',
            Plain(frame.Advances), Jump(frame.Jump), frame.Seed0, frame.Seed1, frame.Animation, step,
            frame.Species, frame.Level, ShinyXor(frame.Shiny), frame.Gender, frame.Nature, frame.Ability,
            Item(frame.Item), frame.EC, frame.PID,
            $"{frame.H}/{frame.A}/{frame.B}/{frame.C}/{frame.D}/{frame.S}",
            Match(frame.Height, @"^[XSML]+ \((\d+)\)$"), mark, brilliant,
            frame.EggMove is "" or "None" ? "-" : frame.EggMove);
    }

    /// <summary>去掉千分位。</summary>
    public static string Plain(string number) =>
        ulong.Parse(number, NumberStyles.AllowThousands, CultureInfo.InvariantCulture)
            .ToString(CultureInfo.InvariantCulture);

    public static string Jump(string jump) => Match(jump, @"^\+(\d+)$");

    /// <summary>闪光的异或值，0 是方块，1 到 15 是星形，不闪为“-”。</summary>
    private static string ShinyXor(string shiny) => shiny switch
    {
        "No" => "-",
        "Square" => "0",
        _ => Match(shiny, @"^Star \((\d+)\)$"),
    };

    /// <summary>去掉概率后缀。没有持有物为“-”。</summary>
    private static string Item(string item) => item is "" or "None" ? "-" : Match(item, @"^(.+) \(\d+%\)$");

    private static string Match(string text, string pattern)
    {
        var match = Regex.Match(text, pattern, RegexOptions.CultureInvariant);
        return match.Success
            ? match.Groups[1].Value
            : throw new InvalidDataException($"上游的字段 {text} 不是预想的写法");
    }

    private static void CheckExpected(OverworldCase item, List<string> rows)
    {
        var columns = OverworldColumns.Split('|');
        foreach (var (column, values) in item.Expect)
        {
            // 清单里的列名用短名，与输出的列名只差 shiny。
            var index = Array.IndexOf(columns, column == "shiny" ? "shiny_xor" : column);
            if (index < 0) throw new InvalidDataException($"{item.Name}：没有列 {column}");
            var seen = rows.Select(row => row.Split('|')[index]).ToHashSet();
            foreach (var value in values.Where(value => !seen.Contains(value)))
            {
                Report.Problem($"{item.Name}：{column} 里没有出现 {value}");
            }
        }
    }

    public static Table Loto(LotoCase item)
    {
        // 上游按下标取第 2 到第 6 个字符，不足 6 位会越界。
        if (item.Ids.Any(id => id.Length != 6 || !id.All(char.IsAsciiDigit)))
        {
            throw new InvalidDataException($"{item.Name}：ID 要写成 6 位数字，不足的在左边补 0");
        }
        var config = ItemConfig(item.Weather, item.MenuClose);
        config.IDs = [.. item.Ids];
        var (s0, s1) = Text.State(item.State);
        var frames = LotoID.Generate(s0, s1, 0, item.Last, config).GetAwaiter().GetResult();
        return Items(item.Name, "advances|jump|s0|s1|motion|number|prize", item.Last,
            [.. frames.Select(frame => string.Join('|', Plain(frame.Advances), Jump(frame.Jump), frame.Seed0,
                frame.Seed1, frame.Animation, frame.ID, frame.Prize == "None" ? "-" : frame.Prize))]);
    }

    public static Table Cram(CramomaticCase item)
    {
        if (item.Inputs.Length != 4) throw new InvalidDataException($"{item.Name}：要四个投入");
        var config = ItemConfig(item.Weather, item.MenuClose);
        config.CramomaticInputs = [.. item.Inputs.Select(Parse<CramomaticInputItemType>)];
        var (s0, s1) = Text.State(item.State);
        var frames = Cramomatic.Generate(s0, s1, 0, item.Last, config).GetAwaiter().GetResult();
        return Items(item.Name, "advances|jump|s0|s1|motion|item|bonus", item.Last,
            [.. frames.Select(frame => string.Join('|', Plain(frame.Advances), Jump(frame.Jump), frame.Seed0,
                frame.Seed1, frame.Animation, frame.Prize, frame.Bonus ? 1 : 0))]);
    }

    private static GeneratorConfig ItemConfig(string weather, MenuCloseSetup? menuClose) => new()
    {
        Weather = Text.Weathers[weather],
        ConsiderMenuClose = menuClose is not null,
        MenuCloseNPCs = menuClose?.Npcs ?? 0,
        MenuCloseIsHoldingDirection = menuClose?.Holding ?? false,
    };

    private static Table Items(string name, string columns, ulong last, List<string> rows) =>
        (ulong)rows.Count == last + 1
            ? Table.Head(name, columns, rows)
            : throw new InvalidDataException($"{name}：只得到 {rows.Count} 帧");
}
