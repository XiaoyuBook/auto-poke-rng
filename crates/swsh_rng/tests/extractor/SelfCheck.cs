namespace SwshVectors;

/// <summary>设计稿第 5.5 节里两份独立实现都核对过的样例帧。对不上说明提取器或环境有问题。</summary>
internal static class SelfCheck
{
    /// <summary>整行核对：场景、行号、期望的一行。</summary>
    private static readonly (string scenario, int row, string expected)[] Rows =
    [
        ("sample-static", 0, "0|8|0123456789ABCDEF|FEDCBA9876543210|S|-|Bronzong|46|-|-|Modest|Heatproof (2)|-|306D6B74|B16599E7|10/16/31/5/23/16|86|-|-|-"),
        ("sample-static", 3, "3|7|2345761F45BB87E9|E2C59583CDE5B470|S|-|Bronzong|46|-|-|Modest|Levitate (1)|-|34084E93|D9EABD09|7/12/9/26/30/3|118|-|-|-"),
        ("sample-symbol", 0, "0|61|0123456789ABCDEF|FEDCBA9876543210|S|-|Wingull|7|-|F|Lax|Hydration (2)|Pretty Feather|C6751332|E91CF13C|19/15/12/18/21/23|64|-|N|-"),
        ("sample-symbol", 4, "4|62|3D59D04552E476EF|0BC67338301C7391|P|-|Wingull|8|-|F|Lax|Hydration (2)|Pretty Feather|C6751332|E91CF13C|19/15/12/18/21/23|64|-|N|-"),
        ("sample-hidden", 0, "0|44|0123456789ABCDEF|FEDCBA9876543210|S|2|Joltik|8|-|F|Hasty|Compound Eyes (1)|-|FC1F0BB9|C26FF9C4|24/23/4/21/19/8|152|Uncommon|-|-"),
        ("sample-hidden", 3, "3|43|2345761F45BB87E9|E2C59583CDE5B470|S|1|Joltik|7|-|F|Modest|Compound Eyes (1)|-|D9405C09|F620CAA7|30/28/17/4/29/26|126|-|-|-"),
    ];

    /// <summary>只核对一列：场景、列名、从第 0 行起的取值。</summary>
    private static readonly (string scenario, string column, string[] expected)[] Columns =
    [
        ("sample-symbol", "jump", ["61", "60", "59", "63", "62"]),
        ("sample-hidden", "jump", ["44", "43", "42", "43", "45"]),
        ("loto-sample", "number", ["18989", "18989", "89899", "89899"]),
        ("cram-sample", "item", ["Dive Ball", "Dive Ball", "Dive Ball", "Poké Ball"]),
    ];

    public static void Run(IReadOnlyCollection<Table> tables)
    {
        foreach (var (scenario, row, expected) in Rows)
        {
            Compare($"{scenario} 第 {row} 行", Find(tables, scenario).Rows[row], expected);
        }
        foreach (var (scenario, column, expected) in Columns)
        {
            var found = Find(tables, scenario);
            var index = Array.IndexOf(found.Columns.Split('|'), column);
            var actual = found.Rows.Take(expected.Length).Select(row => row.Split('|')[index]);
            Compare($"{scenario} 的 {column}", string.Join(", ", actual), string.Join(", ", expected));
        }
    }

    private static Table Find(IReadOnlyCollection<Table> tables, string name) =>
        tables.Single(table => table.Name == name);

    private static void Compare(string what, string actual, string expected)
    {
        if (actual != expected) Report.Problem($"{what}与核对过的样例不符：\n  得到 {actual}\n  应为 {expected}");
    }
}
