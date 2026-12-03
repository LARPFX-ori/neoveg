// Script de fábrica do Neoveg — Exportar legendas fechadas (SRT / WebVTT).
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Exporta os marcadores de comando de legenda (CEA-608, CEA-708, Caption,
// WMClosedCaption) de Project.CommandMarkers para SubRip (.srt) ou WebVTT (.vtt).

using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Text;
using System.Windows.Forms;
using ScriptPortal.Vegas;

public class EntryPoint
{
    private const long DefaultLastCueDurationMs = 4000;

    private sealed class CaptionPoint
    {
        public int Order;
        public long StartMs;
        public string Channel;
        public string Text;
    }

    private sealed class ExportCue
    {
        public long StartMs;
        public long EndMs;
        public string Text;
    }

    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null)
        {
            return;
        }

        var points = new List<CaptionPoint>();
        int order = 0;
        foreach (CommandMarker cm in vegas.Project.CommandMarkers)
        {
            if (cm == null)
            {
                continue;
            }
            string channel = CaptionChannelKey(cm.CommandType);
            if (channel == null)
            {
                continue;
            }
            long ms = (long)Math.Round(cm.Position != null ? cm.Position.Milliseconds : 0.0);
            if (ms < 0)
            {
                ms = 0;
            }
            points.Add(new CaptionPoint
            {
                Order = order++,
                StartMs = ms,
                Channel = channel,
                Text = (cm.CommandParameter ?? "").Replace("\r\n", "\n").Replace("\r", "\n").Trim(),
            });
        }

        points.Sort((a, b) =>
        {
            int cmp = a.StartMs.CompareTo(b.StartMs);
            return cmp != 0 ? cmp : a.Order.CompareTo(b.Order);
        });

        var cues = new List<ExportCue>();
        for (int i = 0; i < points.Count; i++)
        {
            CaptionPoint cur = points[i];
            if (string.IsNullOrEmpty(cur.Text))
            {
                continue;
            }

            long endMs = cur.StartMs + DefaultLastCueDurationMs;
            for (int j = i + 1; j < points.Count; j++)
            {
                if (points[j].Channel == cur.Channel && points[j].StartMs > cur.StartMs)
                {
                    endMs = points[j].StartMs;
                    break;
                }
            }
            cues.Add(new ExportCue
            {
                StartMs = cur.StartMs,
                EndMs = endMs,
                Text = cur.Text,
            });
        }

        if (cues.Count == 0)
        {
            vegas.ShowMessage("Exportar legendas fechadas: nenhum marcador de legenda encontrado em Project.CommandMarkers.");
            return;
        }

        string outPath;
        using (var dlg = new SaveFileDialog())
        {
            dlg.Title = "Exportar legendas fechadas";
            dlg.Filter = "SubRip (*.srt)|*.srt|WebVTT (*.vtt)|*.vtt";
            dlg.DefaultExt = "srt";
            dlg.OverwritePrompt = true;
            if (!string.IsNullOrEmpty(vegas.Project.FilePath))
            {
                string dir = Path.GetDirectoryName(vegas.Project.FilePath);
                if (!string.IsNullOrEmpty(dir) && Directory.Exists(dir))
                {
                    dlg.InitialDirectory = dir;
                }
                string stem = Path.GetFileNameWithoutExtension(vegas.Project.FilePath);
                dlg.FileName = string.IsNullOrWhiteSpace(stem) ? "legendas.srt" : stem + ".srt";
            }
            else
            {
                dlg.FileName = "legendas.srt";
            }
            if (dlg.ShowDialog() != DialogResult.OK || string.IsNullOrWhiteSpace(dlg.FileName))
            {
                return;
            }
            outPath = dlg.FileName;
        }

        bool isVtt = string.Equals(Path.GetExtension(outPath), ".vtt", StringComparison.OrdinalIgnoreCase);
        var sb = new StringBuilder();
        if (isVtt)
        {
            sb.AppendLine("WEBVTT");
            sb.AppendLine();
            for (int i = 0; i < cues.Count; i++)
            {
                sb.Append(FormatTime(cues[i].StartMs, '.'));
                sb.Append(" --> ");
                sb.AppendLine(FormatTime(cues[i].EndMs, '.'));
                sb.AppendLine(cues[i].Text);
                sb.AppendLine();
            }
        }
        else
        {
            for (int i = 0; i < cues.Count; i++)
            {
                sb.AppendLine((i + 1).ToString(CultureInfo.InvariantCulture));
                sb.Append(FormatTime(cues[i].StartMs, ','));
                sb.Append(" --> ");
                sb.AppendLine(FormatTime(cues[i].EndMs, ','));
                sb.AppendLine(cues[i].Text);
                sb.AppendLine();
            }
        }

        File.WriteAllText(outPath, sb.ToString(), new UTF8Encoding(encoderShouldEmitUTF8Identifier: false));
        vegas.ShowMessage(string.Format(
            "Exportar legendas fechadas: {0} legenda(s) exportada(s) para {1}.",
            cues.Count,
            Path.GetFileName(outPath)));
    }

    private static string CaptionChannelKey(MarkerCommandType type)
    {
        if (type == null || string.IsNullOrWhiteSpace(type.Name))
        {
            return null;
        }
        string n = type.Name.Trim().ToUpperInvariant();
        if (n == "CEA608CC1" || n == "CC1") return "CC1";
        if (n == "CEA608CC2" || n == "CC2") return "CC2";
        if (n == "CEA608CC3" || n == "CC3") return "CC3";
        if (n == "CEA608CC4" || n == "CC4") return "CC4";
        if (n == "CEA708") return "CEA708";
        if (n == "CAPTION" || n == "WMCLOSEDCAPTION" || n == "TEXT") return n;
        return null;
    }

    private static string FormatTime(long totalMs, char decimalSep)
    {
        if (totalMs < 0)
        {
            totalMs = 0;
        }
        long hours = totalMs / 3600000L;
        long mins = (totalMs / 60000L) % 60L;
        long secs = (totalMs / 1000L) % 60L;
        long ms = totalMs % 1000L;
        return string.Format(
            CultureInfo.InvariantCulture,
            "{0:00}:{1:00}:{2:00}{3}{4:000}",
            hours,
            mins,
            secs,
            decimalSep,
            ms);
    }
}
