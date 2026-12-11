// Script de fábrica do Neoveg — Reparar e suavizar trecho indesejado.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Remove a região selecionada na barra de loop (I/O) nos eventos que cruzam o
// trecho, puxa os eventos posteriores em ripple e cria uma sobreposição de
// crossfade suave de duração configurável na emenda.

using System;
using System.Collections.Generic;
using System.Drawing;
using System.Windows.Forms;
using ScriptPortal.Vegas;

public class EntryPoint
{
    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null) return;

        double selStartMs = vegas.Transport.SelectionStart.ToMilliseconds();
        double selLenMs = vegas.Transport.SelectionLength.ToMilliseconds();
        if (selLenMs < 20.0)
        {
            MessageBox.Show(
                "Selecione primeiro o trecho indesejado na régua de tempo (região de loop I/O) antes de executar este script.",
                "Reparar e suavizar trecho",
                MessageBoxButtons.OK,
                MessageBoxIcon.Information);
            return;
        }

        double overlapMs = 200.0;
        bool onlySelectedTracks = false;

        using (var form = new Form())
        {
            form.Text = "Reparar e suavizar trecho — Neoveg";
            form.ClientSize = new Size(390, 195);
            form.FormBorderStyle = FormBorderStyle.FixedDialog;
            form.StartPosition = FormStartPosition.CenterScreen;
            form.MaximizeBox = false;

            var lblInfo = new Label
            {
                Text = string.Format("Trecho selecionado: {0:0.00} s (de {1:0.00} s a {2:0.00} s)",
                    selLenMs / 1000.0, selStartMs / 1000.0, (selStartMs + selLenMs) / 1000.0),
                Left = 14,
                Top = 14,
                Width = 360
            };
            var lOv = new Label { Text = "Sobreposição de crossfade (ms):", Left = 14, Top = 52, Width = 215 };
            var nOv = new NumericUpDown { Left = 236, Top = 49, Width = 135, Minimum = 0, Maximum = 5000, Increment = 25, Value = (decimal)overlapMs };
            var chkSel = new CheckBox { Text = "Aplicar apenas nas trilhas selecionadas", Left = 14, Top = 90, Width = 360 };

            var ok = new Button { Text = "Reparar e suavizar", DialogResult = DialogResult.OK, Left = 146, Top = 142, Width = 134, Height = 32 };
            var cancel = new Button { Text = "Cancelar", DialogResult = DialogResult.Cancel, Left = 286, Top = 142, Width = 86, Height = 32 };

            form.Controls.AddRange(new Control[] { lblInfo, lOv, nOv, chkSel, ok, cancel });
            form.AcceptButton = ok;
            form.CancelButton = cancel;
            if (form.ShowDialog() != DialogResult.OK) return;

            overlapMs = (double)nOv.Value;
            onlySelectedTracks = chkSel.Checked;
        }

        double selEndMs = selStartMs + selLenMs;
        double effectiveShiftMs = selLenMs + overlapMs;
        int repairedTracks = 0;

        using (new UndoBlock("Reparar e suavizar trecho indesejado"))
        {
            foreach (Track tr in vegas.Project.Tracks)
            {
                if (onlySelectedTracks && !tr.Selected) continue;

                var snapshot = new List<TrackEvent>();
                foreach (TrackEvent ev in tr.Events) snapshot.Add(ev);

                bool touchedTrack = false;
                var toRemove = new List<TrackEvent>();
                var toShift = new List<TrackEvent>();

                foreach (TrackEvent ev in snapshot)
                {
                    if (ev.Locked) continue;
                    double s = ev.Start.ToMilliseconds();
                    double e = ev.End.ToMilliseconds();

                    if (e <= selStartMs) continue;

                    if (s >= selEndMs)
                    {
                        toShift.Add(ev);
                        touchedTrack = true;
                    }
                    else if (s >= selStartMs && e <= selEndMs)
                    {
                        toRemove.Add(ev);
                        touchedTrack = true;
                    }
                    else if (s < selStartMs && e > selEndMs)
                    {
                        // Corta no início e no fim do trecho indesejado
                        TrackEvent middle = ev.Split(Timecode.FromMilliseconds(selStartMs - s));
                        if (middle != null)
                        {
                            TrackEvent right = middle.Split(Timecode.FromMilliseconds(selEndMs - middle.Start.ToMilliseconds()));
                            toRemove.Add(middle);
                            if (right != null)
                            {
                                double maxFade = Math.Min(overlapMs, Math.Min(ev.Length.ToMilliseconds(), right.Length.ToMilliseconds()));
                                if (maxFade > 0.0)
                                {
                                    ev.FadeOut.Length = Timecode.FromMilliseconds(maxFade);
                                    right.FadeIn.Length = Timecode.FromMilliseconds(maxFade);
                                }
                                toShift.Add(right);
                            }
                        }
                        touchedTrack = true;
                    }
                    else if (s < selStartMs && e > selStartMs)
                    {
                        ev.Length = Timecode.FromMilliseconds(Math.Max(10.0, selStartMs - s));
                        if (overlapMs > 0.0)
                            ev.FadeOut.Length = Timecode.FromMilliseconds(Math.Min(overlapMs, ev.Length.ToMilliseconds() * 0.5));
                        touchedTrack = true;
                    }
                    else if (s < selEndMs && e > selEndMs)
                    {
                        TrackEvent right = ev.Split(Timecode.FromMilliseconds(selEndMs - s));
                        toRemove.Add(ev);
                        if (right != null)
                        {
                            if (overlapMs > 0.0)
                                right.FadeIn.Length = Timecode.FromMilliseconds(Math.Min(overlapMs, right.Length.ToMilliseconds() * 0.5));
                            toShift.Add(right);
                        }
                        touchedTrack = true;
                    }
                }

                foreach (TrackEvent rem in toRemove) tr.Events.Remove(rem);
                foreach (TrackEvent sh in toShift)
                {
                    double ns = Math.Max(0.0, sh.Start.ToMilliseconds() - effectiveShiftMs);
                    sh.Start = Timecode.FromMilliseconds(ns);
                }

                if (touchedTrack) repairedTracks++;
            }

            vegas.Transport.SelectionLength = new Timecode();
            vegas.Transport.CursorPosition = Timecode.FromMilliseconds(Math.Max(0.0, selStartMs - overlapMs * 0.5));
        }

        MessageBox.Show(
            repairedTracks > 0
                ? string.Format("Trecho removido e suavizado em {0} trilha(s) (crossfade de {1:0} ms).", repairedTracks, overlapMs)
                : "Nenhum evento desbloqueado cruzou o trecho selecionado.",
            "Reparar e suavizar trecho",
            MessageBoxButtons.OK,
            MessageBoxIcon.Information);
    }
}
