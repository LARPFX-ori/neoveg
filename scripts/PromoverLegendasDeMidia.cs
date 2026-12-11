// Script de fábrica do Neoveg — Promover legendas de mídia para a timeline.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Procura arquivos de legenda paralelos (.srt, .vtt, .sbv) ao lado das mídias
// usadas nos eventos da timeline (ou converte Regiões) e promove as falas para
// marcadores de comando (CEA-608 / Caption) alinhados ao offset, recorte e taxa
// de reprodução de cada evento.

using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Text;
using System.Text.RegularExpressions;
using System.Windows.Forms;
using ScriptPortal.Vegas;

public class EntryPoint
{
    private sealed class Cue
    {
        public double StartMs;
        public double EndMs;
        public string Text;
    }

    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null) return;

        bool onlySelected = false;
        bool includeRegions = false;
        bool addEndBlank = true;
        MarkerCommandType cmdType = MarkerCommandType.CEA608CC1;

        using (var form = new Form())
        {
            form.Text = "Promover legendas de mídia — Neoveg";
            form.ClientSize = new Size(430, 245);
            form.FormBorderStyle = FormBorderStyle.FixedDialog;
            form.StartPosition = FormStartPosition.CenterScreen;
            form.MaximizeBox = false;

            var lType = new Label { Text = "Tipo de marcador de legenda:", Left = 14, Top = 16, Width = 190 };
            var cmbType = new ComboBox { Left = 210, Top = 13, Width = 204, DropDownStyle = ComboBoxStyle.DropDownList };
            cmbType.Items.AddRange(new object[] { "CEA-608 CC1", "CEA-708", "Caption (genérico)", "WMClosedCaption" });
            cmbType.SelectedIndex = 0;

            var chkSel = new CheckBox { Text = "Processar apenas eventos selecionados", Left = 14, Top = 52, Width = 395 };
            var chkReg = new CheckBox { Text = "Também promover Regiões da timeline como legendas", Left = 14, Top = 82, Width = 395 };
            var chkBlank = new CheckBox { Text = "Inserir marcador vazio ao final de cada legenda (limpar tela)", Checked = true, Left = 14, Top = 112, Width = 400 };
            var lblHint = new Label { Text = "Busca arquivos .srt, .vtt e .sbv com o mesmo nome ao lado de cada mídia.", Left = 14, Top = 146, Width = 400, Height = 34 };

            var ok = new Button { Text = "Promover", DialogResult = DialogResult.OK, Left = 224, Top = 196, Width = 96, Height = 30 };
            var cancel = new Button { Text = "Cancelar", DialogResult = DialogResult.Cancel, Left = 328, Top = 196, Width = 86, Height = 30 };

            form.Controls.AddRange(new Control[] { lType, cmbType, chkSel, chkReg, chkBlank, lblHint, ok, cancel });
            form.AcceptButton = ok;
            form.CancelButton = cancel;
            if (form.ShowDialog() != DialogResult.OK) return;

            onlySelected = chkSel.Checked;
            includeRegions = chkReg.Checked;
            addEndBlank = chkBlank.Checked;
            switch (cmbType.SelectedIndex)
            {
                case 1: cmdType = MarkerCommandType.CEA708; break;
                case 2: cmdType = MarkerCommandType.Caption; break;
                case 3: cmdType = MarkerCommandType.WMClosedCaption; break;
                default: cmdType = MarkerCommandType.CEA608CC1; break;
            }
        }

        var existingKeys = new HashSet<string>(StringComparer.Ordinal);
        foreach (CommandMarker cm in vegas.Project.CommandMarkers)
        {
            long kMs = (long)Math.Round(cm.Position.ToMilliseconds());
            existingKeys.Add(kMs + "|" + (cm.CommandParameter ?? ""));
        }

        int added = 0;
        int mediaWithSidecar = 0;

        using (new UndoBlock("Promover legendas de mídia"))
        {
            foreach (Track tr in vegas.Project.Tracks)
            {
                foreach (TrackEvent ev in tr.Events)
                {
                    if (!ev.IsVideo()) continue;
                    if (onlySelected && !ev.Selected) continue;
                    if (ev.ActiveTake == null || string.IsNullOrEmpty(ev.ActiveTake.MediaPath)) continue;

                    string sidecar = FindSidecarCaption(ev.ActiveTake.MediaPath);
                    if (string.IsNullOrEmpty(sidecar)) continue;

                    var cues = ParseCaptionFile(sidecar);
                    if (cues.Count == 0) continue;
                    mediaWithSidecar++;

                    double rate = ev.PlaybackRate > 0.001 ? ev.PlaybackRate : 1.0;
                    double takeOffsetMs = ev.ActiveTake.Offset.ToMilliseconds();
                    double evStartMs = ev.Start.ToMilliseconds();
                    double evLenMs = ev.Length.ToMilliseconds();
                    double mediaWinEnd = takeOffsetMs + evLenMs * rate;

                    foreach (Cue cue in cues)
                    {
                        if (cue.EndMs <= takeOffsetMs || cue.StartMs >= mediaWinEnd) continue;
                        double relStart = Math.Max(0.0, (cue.StartMs - takeOffsetMs) / rate);
                        double relEnd = Math.Min(evLenMs, (cue.EndMs - takeOffsetMs) / rate);
                        if (relEnd <= relStart + 20.0) continue;

                        double tlStart = evStartMs + relStart;
                        if (AddUnique(vegas.Project, existingKeys, tlStart, cmdType, cue.Text))
                            added++;
                        if (addEndBlank && AddUnique(vegas.Project, existingKeys, evStartMs + relEnd, cmdType, ""))
                            added++;
                    }
                }
            }

            if (includeRegions)
            {
                foreach (Region reg in vegas.Project.Regions)
                {
                    string lbl = (reg.Label ?? "").Trim();
                    if (string.IsNullOrEmpty(lbl) || reg.Length <= new Timecode()) continue;
                    if (AddUnique(vegas.Project, existingKeys, reg.Position.ToMilliseconds(), cmdType, lbl))
                        added++;
                    if (addEndBlank && AddUnique(vegas.Project, existingKeys, reg.End.ToMilliseconds(), cmdType, ""))
                        added++;
                }
            }
        }

        MessageBox.Show(
            added > 0
                ? string.Format("Promoção concluída: {0} marcador(es) criado(s) a partir de {1} evento(s) com legenda.", added, mediaWithSidecar)
                : "Nenhuma legenda paralela (.srt/.vtt/.sbv) ou região elegível foi encontrada.",
            "Promover legendas de mídia",
            MessageBoxButtons.OK,
            MessageBoxIcon.Information);
    }

    private static bool AddUnique(Project proj, HashSet<string> keys, double ms, MarkerCommandType type, string text)
    {
        long kMs = (long)Math.Round(Math.Max(0.0, ms));
        string key = kMs + "|" + (text ?? "");
        if (!keys.Add(key)) return false;
        proj.CommandMarkers.Add(new CommandMarker(Timecode.FromMilliseconds(kMs), type, text ?? "", "Promovido"));
        return true;
    }

    private static string FindSidecarCaption(string mediaPath)
    {
        string dir = Path.GetDirectoryName(mediaPath);
        string stem = Path.GetFileNameWithoutExtension(mediaPath);
        if (string.IsNullOrEmpty(dir) || string.IsNullOrEmpty(stem)) return null;
        foreach (string ext in new[] { ".srt", ".vtt", ".sbv" })
        {
            string candidate = Path.Combine(dir, stem + ext);
            if (File.Exists(candidate)) return candidate;
        }
        return null;
    }

    private static List<Cue> ParseCaptionFile(string path)
    {
        var cues = new List<Cue>();
        string content = File.ReadAllText(path, Encoding.UTF8).Replace("\r\n", "\n").Replace("\r", "\n");
        string[] blocks = Regex.Split(content, "\n{2,}");
        var arrowRe = new Regex(@"(\d{1,2}:\d{2}:\d{2}[.,]\d{1,3}|\d{1,2}:\d{2}[.,]\d{1,3})\s*(?:-->|,)\s*(\d{1,2}:\d{2}:\d{2}[.,]\d{1,3}|\d{1,2}:\d{2}[.,]\d{1,3})");

        foreach (string block in blocks)
        {
            string[] lines = block.Split('\n');
            int timeLineIdx = -1;
            Match m = null;
            for (int i = 0; i < lines.Length; i++)
            {
                m = arrowRe.Match(lines[i]);
                if (m.Success) { timeLineIdx = i; break; }
            }
            if (timeLineIdx < 0 || m == null) continue;

            double startMs = ParseTimestampMs(m.Groups[1].Value);
            double endMs = ParseTimestampMs(m.Groups[2].Value);
            var textLines = new List<string>();
            for (int i = timeLineIdx + 1; i < lines.Length; i++)
            {
                string t = lines[i].Trim();
                if (t.Length > 0) textLines.Add(t);
            }
            if (textLines.Count > 0 && endMs > startMs)
            {
                cues.Add(new Cue { StartMs = startMs, EndMs = endMs, Text = string.Join("\n", textLines) });
            }
        }
        return cues;
    }

    private static double ParseTimestampMs(string raw)
    {
        string norm = raw.Replace(',', '.');
        string[] parts = norm.Split(':');
        var inv = CultureInfo.InvariantCulture;
        if (parts.Length == 3 &&
            double.TryParse(parts[0], NumberStyles.Float, inv, out double h) &&
            double.TryParse(parts[1], NumberStyles.Float, inv, out double m) &&
            double.TryParse(parts[2], NumberStyles.Float, inv, out double s))
        {
            return (h * 3600.0 + m * 60.0 + s) * 1000.0;
        }
        if (parts.Length == 2 &&
            double.TryParse(parts[0], NumberStyles.Float, inv, out double m2) &&
            double.TryParse(parts[1], NumberStyles.Float, inv, out double s2))
        {
            return (m2 * 60.0 + s2) * 1000.0;
        }
        return 0.0;
    }
}
