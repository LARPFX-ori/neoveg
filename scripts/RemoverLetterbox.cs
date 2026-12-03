// Script de fábrica do Neoveg — Remover letterbox (Corresponder proporção da saída).
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Ajusta o Pan/Crop de eventos de vídeo cuja proporção difere do quadro do
// projeto (barras pretas horizontais ou verticais — letterbox/pillarbox) para
// preencher toda a saída sem distorcer a imagem. É idempotente e preserva o
// centro e a rotação de cada quadro-chave.
// Se houver eventos de vídeo selecionados, atua apenas na seleção; caso
// contrário, em todos os eventos de vídeo do projeto.

using System;
using System.Collections.Generic;
using ScriptPortal.Vegas;

public class EntryPoint
{
    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null)
        {
            return;
        }

        int projW = vegas.Project.Video.Width;
        int projH = vegas.Project.Video.Height;
        if (projW <= 0 || projH <= 0)
        {
            vegas.ShowMessage("Remover letterbox: dimensões de vídeo do projeto inválidas.");
            return;
        }
        double projAspect = (double)projW / projH;

        bool onlySelected = HasSelectedVideoEvents(vegas.Project);
        var targets = new List<VideoEvent>();
        foreach (Track tr in vegas.Project.Tracks)
        {
            if (tr == null || !tr.IsVideo())
            {
                continue;
            }
            foreach (TrackEvent ev in tr.Events)
            {
                if (!(ev is VideoEvent ve))
                {
                    continue;
                }
                if (onlySelected && !ve.Selected)
                {
                    continue;
                }
                targets.Add(ve);
            }
        }

        if (targets.Count == 0)
        {
            vegas.ShowMessage("Remover letterbox: nenhum evento de vídeo encontrado.");
            return;
        }

        int adjusted = 0;
        using (new UndoBlock("Remover letterbox"))
        {
            foreach (VideoEvent ve in targets)
            {
                VideoStream vs = ve.ActiveTake?.Media?.GetVideoStreamByIndex(0);
                if (vs == null || vs.Width <= 0 || vs.Height <= 0)
                {
                    continue;
                }
                double srcAspect = (double)vs.Width / vs.Height;
                if (Math.Abs(srcAspect - projAspect) <= 1e-4)
                {
                    continue;
                }

                float fillScale = (float)Math.Min(srcAspect / projAspect, projAspect / srcAspect);
                ve.MaintainAspectRatio = true;
                ve.VideoMotion.ScaleToFill = true;

                if (ve.VideoMotion.Keyframes.Count == 0)
                {
                    ve.VideoMotion.Keyframes.Add(new VideoMotionKeyframe(vegas.Project, new Timecode()));
                }

                float hw = projW * fillScale * 0.5f;
                float hh = projH * fillScale * 0.5f;
                foreach (VideoMotionKeyframe kf in ve.VideoMotion.Keyframes)
                {
                    VideoMotionVertex c = kf.Center;
                    double rad = kf.Rotation;
                    float cs = (float)Math.Cos(rad);
                    float sn = (float)Math.Sin(rad);
                    kf.Bounds = new VideoMotionBounds(
                        Rot(c, -hw, -hh, cs, sn),
                        Rot(c, hw, -hh, cs, sn),
                        Rot(c, hw, hh, cs, sn),
                        Rot(c, -hw, hh, cs, sn));
                }
                adjusted++;
            }
        }

        if (adjusted == 0)
        {
            vegas.ShowMessage("Remover letterbox: nenhum evento com proporção diferente da saída do projeto.");
        }
        else
        {
            vegas.ShowMessage(string.Format("Remover letterbox: {0} evento(s) ajustado(s).", adjusted));
        }
    }

    private static VideoMotionVertex Rot(VideoMotionVertex c, float lx, float ly, float cs, float sn)
    {
        return new VideoMotionVertex(c.X + lx * cs - ly * sn, c.Y + lx * sn + ly * cs);
    }

    private static bool HasSelectedVideoEvents(Project project)
    {
        foreach (Track tr in project.Tracks)
        {
            if (tr == null || !tr.IsVideo())
            {
                continue;
            }
            foreach (TrackEvent ev in tr.Events)
            {
                if (ev != null && ev.Selected)
                {
                    return true;
                }
            }
        }
        return false;
    }
}
