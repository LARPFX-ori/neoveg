// Script de fábrica do Neoveg — Agrupar eventos de vídeo e áudio.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Procura eventos soltos (ainda fora de grupo) de vídeo e de áudio que começam
// e terminam juntos na timeline e os reúne em TrackEventGroup.
// Se houver eventos selecionados, atua apenas na seleção; caso contrário, no
// projeto inteiro.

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

        bool onlySelected = HasSelectedEvents(vegas.Project);
        var videos = new List<TrackEvent>();
        var audios = new List<TrackEvent>();

        foreach (Track track in vegas.Project.Tracks)
        {
            if (track == null)
            {
                continue;
            }
            foreach (TrackEvent ev in track.Events)
            {
                if (ev == null || ev.IsGrouped)
                {
                    continue;
                }
                if (onlySelected && !ev.Selected)
                {
                    continue;
                }
                if (ev.IsVideo())
                {
                    videos.Add(ev);
                }
                else if (ev.IsAudio())
                {
                    audios.Add(ev);
                }
            }
        }

        if (videos.Count == 0 || audios.Count == 0)
        {
            vegas.ShowMessage("Agrupar eventos de vídeo e áudio: nenhum par solto encontrado.");
            return;
        }

        double fps = vegas.Project.Video.FrameRate;
        double tolMs = fps > 0.0 ? Math.Max(1.0, 1000.0 / fps) : 33.4;

        var usedAudio = new HashSet<TrackEvent>();
        var usedVideo = new HashSet<TrackEvent>();
        int groupsCreated = 0;
        int eventsGrouped = 0;

        using (new UndoBlock("Agrupar eventos de vídeo e áudio"))
        {
            // 1a passada: mesma mídia e mesma posição/duração (aceita várias
            // trilhas de áudio alinhadas ao mesmo clipe de vídeo).
            foreach (TrackEvent v in videos)
            {
                var matched = new List<TrackEvent>();
                foreach (TrackEvent a in audios)
                {
                    if (usedAudio.Contains(a))
                    {
                        continue;
                    }
                    if (SameMedia(v, a) && Aligned(v, a, tolMs))
                    {
                        matched.Add(a);
                    }
                }
                if (matched.Count > 0)
                {
                    var group = new TrackEventGroup(vegas.Project);
                    vegas.Project.TrackEventGroups.Add(group);
                    group.Add(v);
                    usedVideo.Add(v);
                    eventsGrouped++;
                    foreach (TrackEvent a in matched)
                    {
                        group.Add(a);
                        usedAudio.Add(a);
                        eventsGrouped++;
                    }
                    groupsCreated++;
                }
            }

            // 2a passada: eventos restantes de mídias separadas (ex.: gravador
            // externo) com início e duração alinhados, escolhendo a trilha mais
            // próxima.
            foreach (TrackEvent v in videos)
            {
                if (usedVideo.Contains(v))
                {
                    continue;
                }
                TrackEvent best = null;
                int bestDist = int.MaxValue;
                int vIdx = v.Track != null ? v.Track.Index : 0;
                foreach (TrackEvent a in audios)
                {
                    if (usedAudio.Contains(a) || !Aligned(v, a, tolMs))
                    {
                        continue;
                    }
                    int aIdx = a.Track != null ? a.Track.Index : 0;
                    int dist = Math.Abs(aIdx - vIdx);
                    if (dist < bestDist)
                    {
                        bestDist = dist;
                        best = a;
                    }
                }
                if (best != null)
                {
                    var group = new TrackEventGroup(vegas.Project);
                    vegas.Project.TrackEventGroups.Add(group);
                    group.Add(v);
                    group.Add(best);
                    usedVideo.Add(v);
                    usedAudio.Add(best);
                    groupsCreated++;
                    eventsGrouped += 2;
                }
            }
        }

        if (groupsCreated == 0)
        {
            vegas.ShowMessage("Agrupar eventos de vídeo e áudio: nenhum par alinhado encontrado.");
        }
        else
        {
            vegas.ShowMessage(string.Format(
                "Agrupar eventos de vídeo e áudio: {0} grupo(s) criado(s) ({1} eventos agrupados).",
                groupsCreated,
                eventsGrouped));
        }
    }

    private static bool HasSelectedEvents(Project project)
    {
        foreach (Track track in project.Tracks)
        {
            if (track == null)
            {
                continue;
            }
            foreach (TrackEvent ev in track.Events)
            {
                if (ev != null && ev.Selected)
                {
                    return true;
                }
            }
        }
        return false;
    }

    private static bool SameMedia(TrackEvent a, TrackEvent b)
    {
        Take ta = a.ActiveTake;
        Take tb = b.ActiveTake;
        if (ta == null || tb == null)
        {
            return false;
        }
        if (ta.Media != null && tb.Media != null && ta.Media == tb.Media)
        {
            return true;
        }
        string pa = ta.MediaPath ?? "";
        string pb = tb.MediaPath ?? "";
        if (pa.Length == 0 || pb.Length == 0)
        {
            return false;
        }
        var cmp = OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal;
        return string.Equals(pa, pb, cmp);
    }

    private static bool Aligned(TrackEvent a, TrackEvent b, double tolMs)
    {
        double ds = Math.Abs(a.Start.ToMilliseconds() - b.Start.ToMilliseconds());
        double dl = Math.Abs(a.Length.ToMilliseconds() - b.Length.ToMilliseconds());
        return ds <= tolMs && dl <= tolMs;
    }
}
