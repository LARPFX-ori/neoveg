// Script de fábrica do Neoveg — Promover marcadores de mídia para a timeline.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Lê marcadores embutidos em arquivos WAV (chunks RIFF 'cue ' e 'LIST'/'adtl'
// com 'labl') ou em arquivos paralelos (.cue / .markers.txt) das mídias usadas
// nos eventos e promove-os para Project.Markers alinhados ao offset, recorte e
// taxa de reprodução de cada evento.

using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Text;
using System.Text.RegularExpressions;
using System.Windows.Forms;
using ScriptPortal.Vegas;

public class EntryPoint
{
    private sealed class MediaMark
    {
        public double PosMs;
        public string Label;
    }

    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null) return;

        bool anySelected = false;
        foreach (Track tr in vegas.Project.Tracks)
            foreach (TrackEvent ev in tr.Events)
                if (ev.Selected) { anySelected = true; break; }

        var existing = new HashSet<string>(StringComparer.Ordinal);
        foreach (Marker m in vegas.Project.Markers)
            existing.Add(((long)Math.Round(m.Position.ToMilliseconds())) + "|" + (m.Label ?? ""));

        var cache = new Dictionary<string, List<MediaMark>>(StringComparer.OrdinalIgnoreCase);
        int added = 0;

        using (new UndoBlock("Promover marcadores de mídia"))
        {
            foreach (Track tr in vegas.Project.Tracks)
            {
                foreach (TrackEvent ev in tr.Events)
                {
                    if (anySelected && !ev.Selected) continue;
                    if (ev.ActiveTake == null || string.IsNullOrEmpty(ev.ActiveTake.MediaPath)) continue;

                    string path = ev.ActiveTake.MediaPath;
                    if (!cache.TryGetValue(path, out var marks))
                    {
                        marks = ExtractMediaMarkers(path);
                        cache[path] = marks;
                    }
                    if (marks.Count == 0) continue;

                    double rate = ev.PlaybackRate > 0.001 ? ev.PlaybackRate : 1.0;
                    double offsetMs = ev.ActiveTake.Offset.ToMilliseconds();
                    double evStartMs = ev.Start.ToMilliseconds();
                    double evLenMs = ev.Length.ToMilliseconds();
                    double winEndMs = offsetMs + evLenMs * rate;

                    foreach (var mk in marks)
                    {
                        if (mk.PosMs < offsetMs || mk.PosMs > winEndMs) continue;
                        double tlMs = evStartMs + (mk.PosMs - offsetMs) / rate;
                        long keyMs = Math.Max(0L, (long)Math.Round(tlMs));
                        string key = keyMs + "|" + (mk.Label ?? "");
                        if (existing.Add(key))
                        {
                            vegas.Project.Markers.Add(new Marker(Timecode.FromMilliseconds(keyMs), mk.Label ?? ""));
                            added++;
                        }
                    }
                }
            }
        }

        MessageBox.Show(
            added > 0
                ? string.Format("{0} marcador(es) de mídia promovido(s) para a timeline.", added)
                : "Nenhum marcador embutido em WAV (cue/labl) ou arquivo paralelo (.cue/.markers.txt) encontrado nas mídias.",
            "Promover marcadores de mídia",
            MessageBoxButtons.OK,
            MessageBoxIcon.Information);
    }

    private static List<MediaMark> ExtractMediaMarkers(string mediaPath)
    {
        var list = new List<MediaMark>();
        if (!File.Exists(mediaPath)) return list;

        if (mediaPath.EndsWith(".wav", StringComparison.OrdinalIgnoreCase))
        {
            try { ReadWavCueMarkers(mediaPath, list); } catch { }
        }

        string dir = Path.GetDirectoryName(mediaPath) ?? "";
        string stem = Path.GetFileNameWithoutExtension(mediaPath) ?? "";
        string cuePath = Path.Combine(dir, stem + ".cue");
        if (File.Exists(cuePath))
        {
            try { ReadCueSheet(cuePath, list); } catch { }
        }

        string txtPath = Path.Combine(dir, stem + ".markers.txt");
        if (File.Exists(txtPath))
        {
            try { ReadMarkerText(txtPath, list); } catch { }
        }
        return list;
    }

    private static void ReadWavCueMarkers(string path, List<MediaMark> dest)
    {
        using (var fs = File.OpenRead(path))
        using (var br = new BinaryReader(fs))
        {
            if (fs.Length < 12) return;
            string riff = Encoding.ASCII.GetString(br.ReadBytes(4));
            br.ReadUInt32();
            string wave = Encoding.ASCII.GetString(br.ReadBytes(4));
            if ((riff != "RIFF" && riff != "RF64") || wave != "WAVE") return;

            uint sampleRate = 48000;
            var cueSamples = new Dictionary<uint, uint>();
            var labels = new Dictionary<uint, string>();

            while (fs.Position + 8 <= fs.Length)
            {
                string id = Encoding.ASCII.GetString(br.ReadBytes(4));
                uint size = br.ReadUInt32();
                long nextPos = fs.Position + size + (size % 2);
                if (nextPos > fs.Length) break;

                if (id == "fmt " && size >= 16)
                {
                    br.ReadUInt16();
                    br.ReadUInt16();
                    sampleRate = br.ReadUInt32();
                }
                else if (id == "cue " && size >= 4)
                {
                    uint count = br.ReadUInt32();
                    for (uint i = 0; i < count && fs.Position + 24 <= nextPos; i++)
                    {
                        uint cueId = br.ReadUInt32();
                        uint pos = br.ReadUInt32();
                        br.ReadBytes(12);
                        uint sampleOff = br.ReadUInt32();
                        cueSamples[cueId] = sampleOff > 0 ? sampleOff : pos;
                    }
                }
                else if (id == "LIST" && size >= 4)
                {
                    string listType = Encoding.ASCII.GetString(br.ReadBytes(4));
                    if (listType == "adtl")
                    {
                        while (fs.Position + 8 <= nextPos)
                        {
                            string subId = Encoding.ASCII.GetString(br.ReadBytes(4));
                            uint subSize = br.ReadUInt32();
                            long subNext = fs.Position + subSize + (subSize % 2);
                            if (subNext > nextPos) break;
                            if (subId == "labl" && subSize >= 4)
                            {
                                uint cid = br.ReadUInt32();
                                byte[] raw = br.ReadBytes((int)Math.Min(subSize - 4, 256));
                                string lbl = Encoding.UTF8.GetString(raw).TrimEnd('\0').Trim();
                                labels[cid] = lbl;
                            }
                            fs.Position = subNext;
                        }
                    }
                }
                fs.Position = nextPos;
            }

            if (sampleRate == 0) sampleRate = 48000;
            foreach (var kv in cueSamples)
            {
                double ms = kv.Value * 1000.0 / sampleRate;
                string lbl = labels.TryGetValue(kv.Key, out string found) ? found : ("Cue " + kv.Key);
                dest.Add(new MediaMark { PosMs = ms, Label = lbl });
            }
        }
    }

    private static void ReadCueSheet(string path, List<MediaMark> dest)
    {
        string curTitle = "";
        var idxRe = new Regex(@"INDEX\s+01\s+(\d+):(\d+):(\d+)", RegexOptions.IgnoreCase);
        foreach (string raw in File.ReadAllLines(path, Encoding.UTF8))
        {
            string line = raw.Trim();
            if (line.StartsWith("TITLE ", StringComparison.OrdinalIgnoreCase))
            {
                curTitle = line.Substring(6).Trim().Trim('"');
            }
            else
            {
                Match m = idxRe.Match(line);
                if (m.Success)
                {
                    int mm = int.Parse(m.Groups[1].Value, CultureInfo.InvariantCulture);
                    int ss = int.Parse(m.Groups[2].Value, CultureInfo.InvariantCulture);
                    int ff = int.Parse(m.Groups[3].Value, CultureInfo.InvariantCulture);
                    double ms = (mm * 60.0 + ss + ff / 75.0) * 1000.0;
                    dest.Add(new MediaMark { PosMs = ms, Label = curTitle });
                }
            }
        }
    }

    private static void ReadMarkerText(string path, List<MediaMark> dest)
    {
        var re = new Regex(@"^(\d{1,2}):(\d{2})(?::(\d{2})(?:[.,](\d{1,3}))?)?\s+(.+)$");
        foreach (string raw in File.ReadAllLines(path, Encoding.UTF8))
        {
            Match m = re.Match(raw.Trim());
            if (!m.Success) continue;
            double ms;
            if (m.Groups[3].Success)
            {
                int h = int.Parse(m.Groups[1].Value, CultureInfo.InvariantCulture);
                int min = int.Parse(m.Groups[2].Value, CultureInfo.InvariantCulture);
                int sec = int.Parse(m.Groups[3].Value, CultureInfo.InvariantCulture);
                int frac = m.Groups[4].Success ? int.Parse(m.Groups[4].Value.PadRight(3, '0'), CultureInfo.InvariantCulture) : 0;
                ms = (h * 3600L + min * 60L + sec) * 1000.0 + frac;
            }
            else
            {
                int min = int.Parse(m.Groups[1].Value, CultureInfo.InvariantCulture);
                int sec = int.Parse(m.Groups[2].Value, CultureInfo.InvariantCulture);
                ms = (min * 60L + sec) * 1000.0;
            }
            dest.Add(new MediaMark { PosMs = ms, Label = m.Groups[5].Value.Trim() });
        }
    }
}
