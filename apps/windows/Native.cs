// The native library's one call: a JSON request in, a JSON answer out (superci-app-model's `api`).
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;

namespace SuperCI;

static partial class Native
{
    [LibraryImport("superci_native.dll", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint superci_call(string request);

    [LibraryImport("superci_native.dll")]
    private static partial void superci_free(nint answer);

    /// <summary>Asks `op`, with these fields: its answer (an object; `error` when it failed).</summary>
    public static JsonObject Call(string op, JsonObject? with = null)
    {
        var request = with ?? new JsonObject();
        request["op"] = op;
        var answer = superci_call(request.ToJsonString());
        try { return JsonNode.Parse(Marshal.PtrToStringUTF8(answer) ?? "{}")?.AsObject() ?? new JsonObject(); }
        finally { superci_free(answer); }
    }

    /// <summary>Asked away from the window's thread.</summary>
    public static Task<JsonObject> CallAsync(string op, JsonObject? with = null) => Task.Run(() => Call(op, with));

    public static string Text(this JsonNode? n, string key) => n?[key]?.GetValue<string>() ?? "";
    public static bool Flag(this JsonNode? n, string key) => n?[key] is JsonValue v && v.TryGetValue(out bool b) && b;
    public static int Number(this JsonNode? n, string key) => n?[key] is JsonValue v && v.TryGetValue(out int i) ? i : 0;
    public static IEnumerable<JsonNode> Items(this JsonNode? n, string key) => (n?[key] as JsonArray)?.OfType<JsonNode>() ?? [];
}
