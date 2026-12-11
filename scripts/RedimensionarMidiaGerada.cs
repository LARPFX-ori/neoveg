// Script de fábrica do Neoveg — Redimensionar mídia gerada para o projeto.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Localiza todos os eventos de vídeo com mídia gerada (ou selecionados) e
// ajusta o enquadramento VideoMotion / Pan-Crop para coincidir com a resolução
// Width x Height atual do projeto, sem barras pretas nem distorção.

using System;
using System.Windows.Forms;
using ScriptPortal.Vegas;

public class EntryPoint
{
    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null) return;

        int projW = vegas.Project.Video.Width > 0 ? vegas.Project.Video.Width : 1920;
        int projH = vegas.Project.Video.Height > 0 ? vegas.Project.Video.Height : 1080;

        bool anySelected = false;
        foreach (Track tr in vegas.Project.Tracks)
            foreach (TrackEvent ev in tr.Events)
                if (ev.Selected && ev is VideoEvent) { anySelected = true; break; }

        int resized = 0;

        using (new UndoBlock("Redimensionar mídia gerada"))
        {
            foreach (Track tr in vegas.Project.Tracks)
            {
                if (!(tr is VideoTrack)) continue;
                foreach (TrackEvent ev in tr.Events)
                {
                    if (!(ev is VideoEvent ve) || ve.Locked) continue;
                    if (anySelected && !ve.Selected) continue;
                    if (ve.ActiveTake == null || ve.ActiveTake.Media == null) continue;
                    if (!ve.ActiveTake.Media.IsGenerated()) continue;

                    ve.MaintainAspectRatio = true;
                    ve.VideoMotion.ScaleToFill = true;

                    foreach (VideoMotionKeyframe kf in ve.VideoMotion.Keyframes)
                    {
                        float curW = Math.Max(1f, kf.TopRight.X - kf.TopLeft.X);
                        float curH = Math.Max(1f, kf.BottomLeft.Y - kf.TopLeft.Y);
                        float sx = projW / curW;
                        float sy = projH / curH;
                        if (Math.Abs(sx - 1.0f) > 0.001f || Math.Abs(sy - 1.0f) > 0.001f)
                            kf.ScaleBy(new VideoMotionVertex(sx, sy));

                        float targetCx = projW * 0.5f;
                        float targetCy = projH * 0.5f;
                        float dx = targetCx - kf.Center.X;
                        float dy = targetCy - kf.Center.Y;
                        if (Math.Abs(dx) > 0.5f || Math.Abs(dy) > 0.5f)
                            kf.MoveBy(new VideoMotionVertex(dx, dy));
                    }
                    resized++;
                }
            }
        }

        MessageBox.Show(
            resized > 0
                ? string.Format("{0} evento(s) de mídia gerada ajustado(s) para {1}x{2}.", resized, projW, projH)
                : "Nenhum evento de mídia gerada desbloqueado encontrado.",
            "Redimensionar mídia gerada",
            MessageBoxButtons.OK,
            MessageBoxIcon.Information);
    }
}
