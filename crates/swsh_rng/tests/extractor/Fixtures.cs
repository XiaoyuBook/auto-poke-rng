using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
using owoow.Core.Enums;

namespace SwshVectors;

/// <summary>一组结果。每行一条记录，各列用竖线隔开，列名在 Columns 里。</summary>
internal sealed record Table(string Name, string Columns, int Count, string Sha256, IReadOnlyList<string> Rows)
{
    private const int ShownRows = 32;

    /// <summary>保存全部行。</summary>
    public static Table Full(string name, string columns, IReadOnlyList<string> rows) =>
        new(name, columns, rows.Count, Text.Digest(rows), rows);

    /// <summary>只保存前 32 行，其余由摘要覆盖。</summary>
    public static Table Head(string name, string columns, IReadOnlyList<string> rows) =>
        new(name, columns, rows.Count, Text.Digest(rows), [.. rows.Take(ShownRows)]);

    /// <summary>只保存行数和摘要。</summary>
    public static Table DigestOnly(string name, string columns, IReadOnlyList<string> rows) =>
        new(name, columns, rows.Count, Text.Digest(rows), []);
}

internal static class Text
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true,
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        // 物种名里有弯引号和性别符号，按原样写出来便于阅读。
        Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
    };

    /// <summary>每行之后接一个换行符，按 UTF-8 取 SHA-256。</summary>
    public static string Digest(IEnumerable<string> rows) =>
        Digest(Encoding.UTF8.GetBytes(string.Concat(rows.Select(row => row + "\n"))));

    public static string Digest(byte[] bytes) => Convert.ToHexStringLower(SHA256.HashData(bytes));

    /// <summary>换行固定为 LF，与仓库的换行规则一致，否则清单里的哈希对不上。</summary>
    public static byte[] Json<T>(T value) =>
        Encoding.UTF8.GetBytes(JsonSerializer.Serialize(value, JsonOptions).ReplaceLineEndings("\n") + "\n");

    public static (ulong s0, ulong s1) State(string[] words)
    {
        if (words.Length != 2) throw new InvalidDataException("状态要有两个数");
        return (Word(words[0]), Word(words[1]));
    }

    private static ulong Word(string text) =>
        text.Length == 16
            ? ulong.Parse(text, NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture)
            : throw new InvalidDataException($"状态 {text} 不是 16 位十六进制数");

    public static string State(ulong s0, ulong s1) => $"{s0:X16}|{s1:X16}";

    public static ulong Number(string text) =>
        ulong.Parse(text, NumberStyles.None, CultureInfo.InvariantCulture);

    /// <summary>
    /// 天气名对应的枚举值。不用上游的 Util.GetWeatherType：它漏了沙暴，会换成“全部天气”。
    /// </summary>
    public static readonly IReadOnlyDictionary<string, WeatherType> Weathers = new Dictionary<string, WeatherType>
    {
        ["Normal Weather"] = WeatherType.NormalWeather,
        ["Overcast"] = WeatherType.Overcast,
        ["Raining"] = WeatherType.Raining,
        ["Thunderstorm"] = WeatherType.Thunderstorm,
        ["Intense Sun"] = WeatherType.IntenseSun,
        ["Snowing"] = WeatherType.Snowing,
        ["Snowstorm"] = WeatherType.Snowstorm,
        ["Sandstorm"] = WeatherType.Sandstorm,
        ["Heavy Fog"] = WeatherType.HeavyFog,
    };
}
