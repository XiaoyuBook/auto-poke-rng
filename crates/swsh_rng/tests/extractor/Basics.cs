using owoow.Core;
using owoow.Core.Enums;
using owoow.Core.RNG;
using Env = owoow.Core.RNG.Generators.Misc.Environment;
using EncounterTable = owoow.Core.EncounterTable.EncounterTable;
using MenuClose = owoow.Core.RNG.Generators.Misc.MenuClose;
using SeedFinder = owoow.Core.RNG.Generators.Misc.SeedFinder;
using Xoroshiro = PKHeX.Core.Xoroshiro128Plus;

namespace SwshVectors;

/// <summary>发生器、跳步、测种、关菜单、环境消耗，以及遭遇表和几张常量表。</summary>
internal static class Basics
{
    public static List<Table> Prng(PrngGroup group)
    {
        List<string> next = [], prev = [], bounded = [];
        foreach (var (s0, s1) in group.States.Select(Text.State))
        {
            var rng = new Xoroshiro(s0, s1);
            for (var i = 0; i < group.Length; i++)
            {
                var (a, b) = rng.GetState();
                var value = rng.Next();
                var (c, d) = rng.GetState();
                next.Add($"{Text.State(a, b)}|{value:X16}|{Text.State(c, d)}");
            }
            rng = new Xoroshiro(s0, s1);
            for (var i = 0; i < group.Length; i++)
            {
                var (a, b) = rng.GetState();
                var value = rng.Prev();
                var (c, d) = rng.GetState();
                prev.Add($"{Text.State(a, b)}|{value:X16}|{Text.State(c, d)}");
            }
        }
        foreach (var bound in group.Bounds)
        {
            foreach (var (s0, s1) in group.States.Select(Text.State))
            {
                bounded.Add(Bounded(bound, s0, s1).row);
                // s0 + s1 各位全是 1：上界不是 2 的幂时，第一次取到的数必定被拒绝。
                bounded.Add(Bounded(bound, s0, ~s0).row);
            }
            // 上界接近 2^32 时拒绝率太低，只靠上面构造的状态。
            if ((bound & (bound - 1)) == 0 || bound > 1 << 24) continue;
            var (r0, r1) = Text.State(group.States[^1]);
            var scan = new Xoroshiro(r0, r1);
            for (var found = 0; found < group.SamplesPerBound; scan.Next())
            {
                var (s0, s1) = scan.GetState();
                var (row, consumed) = Bounded(bound, s0, s1);
                if (consumed < 2) continue;
                bounded.Add(row);
                found++;
            }
        }
        return
        [
            Table.Full("next", "s0|s1|value|next_s0|next_s1", next),
            Table.Full("prev", "s0|s1|value|prev_s0|prev_s1", prev),
            Table.Full("next_int", "bound|s0|s1|value|consumed|after_s0|after_s1", bounded),
        ];
    }

    private static (string row, uint consumed) Bounded(uint bound, ulong s0, ulong s1)
    {
        var rng = new Xoroshiro(s0, s1);
        var value = rng.NextInt(bound);
        var (a, b) = rng.GetState();
        var consumed = Util.GetAdvancesPassed(s0, s1, a, b);
        return ($"{bound}|{Text.State(s0, s1)}|{value}|{consumed}|{Text.State(a, b)}", consumed);
    }

    public static List<Table> Jump(JumpGroup group)
    {
        List<string> rows = [];
        foreach (var (s0, s1) in group.States.Select(Text.State))
        {
            foreach (var steps in group.Steps.Select(Text.Number))
            {
                var (a, b) = Util.XoroshiroJump(s0, s1, steps);
                var (c, d) = Util.XoroshiroJumpBack(s0, s1, steps);
                rows.Add($"{steps}|{Text.State(s0, s1)}|{Text.State(a, b)}|{Text.State(c, d)}");
            }
        }
        return [Table.Full("jump", "steps|s0|s1|forward_s0|forward_s1|back_s0|back_s1", rows)];
    }

    public static List<Table> Seed(StateGroup group, ReidentifyCase[] cases)
    {
        List<string> retail = [];
        foreach (var (s0, s1) in group.States.Select(Text.State))
        {
            var motions = Motions(s0, s1, 128);
            // 结果是第 128 次观测之后的状态。
            var (a, b) = SeedFinder.CalculateRetailSeed(motions);
            if ((a, b) != Util.XoroshiroJump(s0, s1, 128)) Report.Problem($"{Text.State(s0, s1)} 的反解与跳步不符");
            retail.Add($"{Text.State(s0, s1)}|{motions}|{Text.State(a, b)}");
        }

        List<string> reidentify = [];
        foreach (var item in cases)
        {
            var (s0, s1) = Text.State(item.State);
            var sequence = SeedFinder.GenerateAnimationSequence(s0, s1, 0, (ulong)item.Length).sequence;
            var pattern = string.Concat(sequence.Skip(item.Offset).Take(item.PatternLength));
            if (pattern.Length != item.PatternLength) throw new InvalidDataException($"{item.Name}：片段越界");
            var (hits, advances, a, b) = SeedFinder.ReidentifySeed(sequence, s0, s1, pattern);
            var end = item.Offset + item.PatternLength;
            var agrees = hits == 1 && advances == end && (a, b) == Util.XoroshiroJump(s0, s1, (ulong)end)
                && Occurrences(string.Concat(sequence), pattern) == 1;
            if (agrees != item.Agrees) Report.Problem($"{item.Name}：上游的行为与预想不同");
            reidentify.Add(
                $"{item.Name}|{Text.State(s0, s1)}|{item.Length}|{item.Offset}|{pattern}|{hits}|{advances}|{Text.State(a, b)}|{(item.Agrees ? 1 : 0)}");
        }
        return
        [
            Table.Full("retail_seed", "s0|s1|motions|after_s0|after_s1", retail),
            Table.Full("reidentify", "name|s0|s1|length|offset|pattern|hits|advances|after_s0|after_s1|agrees", reidentify),
        ];
    }

    private static string Motions(ulong s0, ulong s1, ulong count) =>
        string.Concat(SeedFinder.GenerateAnimationSequence(s0, s1, 0, count).sequence);

    /// <summary>片段出现的次数，互相重叠的也算。</summary>
    private static int Occurrences(string text, string pattern) =>
        Enumerable.Range(0, text.Length - pattern.Length + 1)
            .Count(start => string.CompareOrdinal(text, start, pattern, 0, pattern.Length) == 0);

    public static List<Table> MenuCloses(MenuCloseGroup group, TimelineCase[] timelines)
    {
        List<string> rows = [];
        foreach (var (s0, s1) in group.States.Select(Text.State))
        {
            foreach (var (name, weather) in Text.Weathers)
            {
                foreach (var type in new[] { MenuCloseType.NotHoldingDirection, MenuCloseType.HoldingDirection })
                {
                    for (uint npcs = 0; npcs <= group.MaxNpcs; npcs++)
                    {
                        var rng = new Xoroshiro(s0, s1);
                        var consumed = MenuClose.GetAdvances(ref rng, npcs, type, weather);
                        var (a, b) = rng.GetState();
                        var holding = type == MenuCloseType.HoldingDirection ? 1 : 0;
                        rows.Add($"{Text.State(s0, s1)}|{name}|{holding}|{npcs}|{consumed}|{Text.State(a, b)}");
                    }
                }
            }
        }
        List<Table> tables =
            [Table.Full("menu_close", "s0|s1|weather|holding|npcs|consumed|after_s0|after_s1", rows)];
        foreach (var item in timelines)
        {
            var (s0, s1) = Text.State(item.State);
            var config = new GeneratorConfig
            {
                MenuCloseNPCs = item.Npcs,
                MenuCloseIsHoldingDirection = item.Holding,
                Weather = Text.Weathers[item.Weather],
            };
            // 这个函数在内部跳 start 步，终点不含。
            var frames = MenuClose.Generate(s0, s1, Text.Number(item.Start), Text.Number(item.End), config)
                .GetAwaiter().GetResult();
            tables.Add(Table.Full($"timeline-{item.Name}", "advances|jump|s0|s1",
                [.. frames.Select(frame => $"{Frames.Plain(frame.Advances)}|{Frames.Jump(frame.Jump)}|{frame.Seed0}|{frame.Seed1}")]));
        }
        return tables;
    }

    public static List<Table> Environments(EnvironmentGroup group)
    {
        List<string> rows = [], ticks = [];
        foreach (var (s0, s1) in group.States.Select(Text.State))
        {
            var memory = new Xoroshiro(s0, s1);
            var once = Env.GetMapMemoryRollAdvances(ref memory);
            var (m0, m1) = memory.GetState();
            rows.Add($"map_memory|{Text.State(s0, s1)}|1|{once}|{Text.State(m0, m1)}");
            foreach (var count in group.Counts)
            {
                foreach (var step in new[] { "rain", "area_load", "area_npcs" })
                {
                    var rng = new Xoroshiro(s0, s1);
                    var consumed = step switch
                    {
                        "rain" => Env.GetRainAdvances(ref rng, count),
                        "area_load" => Env.GetAreaLoadAdvances(ref rng, count),
                        _ => Env.GetAreaLoadNPCAdvances(ref rng, count),
                    };
                    var (a, b) = rng.GetState();
                    rows.Add($"{step}|{Text.State(s0, s1)}|{count}|{consumed}|{Text.State(a, b)}");
                }
            }
        }
        foreach (var (name, weather) in Text.Weathers)
        {
            foreach (var fly in new[] { false, true })
            {
                var config = new GeneratorConfig { Weather = weather, ConsiderFly = fly };
                ticks.Add(
                    $"{name}|{(fly ? 1 : 0)}|{config.RainTicksSummary}|{config.RainTicksAfterCloseMenu}|{config.RainTicksOnHiddenStepFail}");
            }
        }
        return
        [
            Table.Full("environment", "step|s0|s1|count|consumed|after_s0|after_s1", rows),
            Table.Full("rain_ticks", "weather|fly|summary|after_close_menu|hidden_step_fail", ticks),
        ];
    }

    /// <summary>上游实际用到的遭遇表（已滤掉不会出现的天气）和个体数据，只留摘要。</summary>
    public static List<Table> Encounter()
    {
        List<Table> tables = [];
        foreach (var game in Enum.GetValues<Game>())
        {
            foreach (var type in Enum.GetValues<EncounterType>())
            {
                List<string> rows = [];
                foreach (var area in Encounters.GetAreaList(game, type))
                {
                    foreach (var weather in Encounters.GetWeatherList(game, type, area))
                    {
                        rows.Add($"{area}|{weather}|{Contents(game, type, area, weather)}");
                    }
                }
                tables.Add(Table.DigestOnly($"{game}-{type}".ToLowerInvariant(),
                    type == EncounterType.Static
                        ? "area|weather|species:level:ability_locked:ability:shiny_locked:guaranteed_ivs:gender_locked,..."
                        : "area|weather|min_level|max_level|species at slot 0,...,slot 99",
                    rows));
            }
        }

        var personal = Encounters.Personal ?? throw new InvalidDataException("上游没有读到个体数据");
        tables.Add(Table.DigestOnly("personal", "species|dev_id|gender|types|abilities|items|egg_moves",
            [.. personal.Select(entry => string.Join('|', entry.Key, entry.Value.DevId, entry.Value.Gender,
                string.Join(',', entry.Value.Types!), string.Join(',', entry.Value.Abilities!),
                string.Join(',', entry.Value.Items!), string.Join(',', entry.Value.EggMoves!)))]));

        // 队首特性的分类。没有效果的不列。
        var abilities = personal.Values.SelectMany(entry => entry.Abilities!)
            .Select(ability => ability[..ability.LastIndexOf(" (", StringComparison.Ordinal)])
            .Distinct().Order(StringComparer.Ordinal);
        List<string> leads = [];
        foreach (var ability in abilities)
        {
            var type = new GeneratorConfig { LeadAbility = ability }.AbilityType;
            if (type != AbilityType.NoEffect)
            {
                leads.Add($"{ability}|{type}|{Util.GetTypePullingLeadAbilityType(ability)}");
            }
        }
        tables.Add(Table.Full("lead_abilities", "ability|effect|pulled_type", leads));

        int[] kos = [0, 1, 19, 20, 49, 50, 99, 100, 199, 200, 299, 300, 499, 500, 999];
        tables.Add(Table.Full("brilliant", "kos|threshold|extra_rolls", [.. kos.Select(count =>
        {
            var (threshold, rolls) = Util.GetBrilliantInfo(count);
            return $"{count}|{threshold}|{rolls}";
        })]));

        AbilityType[] effects =
            [AbilityType.NoEffect, AbilityType.IncreaseEncounterRate, AbilityType.DecreaseEncounterRate];
        tables.Add(Table.Full("hidden_rate", "effect|failed_steps|rate",
            [.. effects.SelectMany(effect => Enumerable.Range(0, 8)
                .Select(step => $"{effect}|{step}|{Util.GetHiddenEncounterModifiedRate((uint)step, effect)}"))]));
        tables.Add(Table.Full("natures", "nature", [.. Util.Natures.Take(25)]));
        return tables;
    }

    private static string Contents(Game game, EncounterType type, string area, string weather)
    {
        static int Flag(bool value) => value ? 1 : 0;

        var table = new EncounterTable(game, type, area, weather, string.Empty);
        if (type == EncounterType.Static)
        {
            return string.Join(',', table.StaticTable.Values.Select(entry =>
                $"{entry.Species}:{entry.Level}:{Flag(entry.IsAbilityLocked)}:{entry.Ability}:{Flag(entry.IsShinyLocked)}:{entry.GuaranteedIVs}:{Flag(entry.IsGenderLocked)}"));
        }
        var first = table.MainTable[0];
        var species = Enumerable.Range(0, 100).Select(slot => table.MainTable[slot].Species);
        return $"{first.MinLevel}|{first.MaxLevel}|{string.Join(',', species)}";
    }
}
