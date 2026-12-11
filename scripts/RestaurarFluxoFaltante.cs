// Script de fábrica do Neoveg — Restaurar fluxo faltante (Add Missing Stream).
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Para cada evento selecionado que perdeu o áudio ou vídeo correspondente da
// mesma mídia, recria o evento complementar com mesma posição, duração, offset,
// fades e taxa de reprodução, agrupando os dois na timeline.

using System;
using System.Collections.Generic;
using System.Windows.Forms;
using ScriptPortal.Vegas;

public class EntryPoint
{
    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null) return;

        var selected = new List<TrackEvent>();
        foreach (Track tr in vegas.Project.Tracks)
        {
            foreach (TrackEvent ev in tr.Events)
            {
                if (ev.Selected && !ev.Locked) selected.Add(ev);
            }
        }

        if (selected.Count == 0)
        {
            MessageBox.Show(
                "Selecione pelo menos um evento de vídeo ou áudio para restaurar o fluxo complementar.",
                "Restaurar fluxo faltante",
                MessageBoxButtons.OK,
                MessageBoxIcon.Information);
            return;
        }

        int restored = 0;
        int skipped = 0;

        using (new UndoBlock("Restaurar fluxo faltante"))
        {
            foreach (TrackEvent ev in selected)
            {
                if (ev.ActiveTake == null || ev.ActiveTake.Media == null)
                {
                    skipped++;
                    continue;
                }

                Media media = ev.ActiveTake.Media;
                bool wantAudio = ev.IsVideo();
                if (HasMatchingCounterpart(vegas.Project, ev, wantAudio))
                {
                    skipped++;
                    continue;
                }

                MediaStream targetStream = FindStream(media, wantAudio ? MediaType.Audio : MediaType.Video);
                if (targetStream == null)
                {
                    skipped++;
                    continue;
                }

                TrackEvent created;
                if (wantAudio)
                {
                    AudioTrack at = FindOrCreateAudioTrack(vegas.Project, ev.Start, ev.End);
                    created = at.AddAudioEvent(ev.Start, ev.Length);
                }
                else
                {
                    VideoTrack vt = FindOrCreateVideoTrack(vegas.Project, ev.Start, ev.End);
                    created = vt.AddVideoEvent(ev.Start, ev.Length);
                }

                Take take = created.AddTake(targetStream, true, ev.ActiveTake.Name);
                if (take != null)
                {
                    take.Offset = ev.ActiveTake.Offset;
                }
                created.Name = ev.Name;
                created.FadeIn.Length = ev.FadeIn.Length;
                created.FadeOut.Length = ev.FadeOut.Length;
                if (Math.Abs(ev.PlaybackRate - 1.0) > 0.0001)
                {
                    created.AdjustPlaybackRate(ev.PlaybackRate, false);
                }

                TrackEventGroup grp = ev.Group;
                if (grp == null)
                {
                    grp = new TrackEventGroup(vegas.Project);
                    vegas.Project.TrackEventGroups.Add(grp);
                    grp.Add(ev);
                }
                grp.Add(created);
                created.Selected = true;
                restored++;
            }
        }

        MessageBox.Show(
            restored > 0
                ? string.Format("{0} fluxo(s) restaurado(s) e agrupado(s) ({1} ignorado(s)).", restored, skipped)
                : "Nenhum evento selecionado precisava de fluxo complementar (ou a mídia de origem possui apenas um stream).",
            "Restaurar fluxo faltante",
            MessageBoxButtons.OK,
            MessageBoxIcon.Information);
    }

    private static MediaStream FindStream(Media media, MediaType type)
    {
        foreach (MediaStream ms in media.Streams)
            if (ms.MediaType == type) return ms;
        return null;
    }

    private static bool HasMatchingCounterpart(Project proj, TrackEvent ev, bool wantAudio)
    {
        if (ev.Group != null)
        {
            foreach (TrackEvent member in ev.Group)
            {
                if (member != ev && ((wantAudio && member.IsAudio()) || (!wantAudio && member.IsVideo())))
                    return true;
            }
        }
        string path = ev.ActiveTake != null ? ev.ActiveTake.MediaPath : "";
        double sMs = ev.Start.ToMilliseconds();
        foreach (Track tr in proj.Tracks)
        {
            if (wantAudio && !(tr is AudioTrack)) continue;
            if (!wantAudio && !(tr is VideoTrack)) continue;
            foreach (TrackEvent other in tr.Events)
            {
                if (Math.Abs(other.Start.ToMilliseconds() - sMs) < 5.0 &&
                    other.ActiveTake != null &&
                    string.Equals(other.ActiveTake.MediaPath, path, StringComparison.OrdinalIgnoreCase))
                    return true;
            }
        }
        return false;
    }

    private static bool TrackFreeInRange(Track tr, Timecode start, Timecode end)
    {
        foreach (TrackEvent ev in tr.Events)
        {
            if (ev.Start < end && ev.End > start) return false;
        }
        return true;
    }

    private static AudioTrack FindOrCreateAudioTrack(Project proj, Timecode start, Timecode end)
    {
        foreach (Track tr in proj.Tracks)
            if (tr is AudioTrack at && TrackFreeInRange(at, start, end)) return at;
        return proj.AddAudioTrack();
    }

    private static VideoTrack FindOrCreateVideoTrack(Project proj, Timecode start, Timecode end)
    {
        foreach (Track tr in proj.Tracks)
            if (tr is VideoTrack vt && TrackFreeInRange(vt, start, end)) return vt;
        return proj.AddVideoTrack();
    }
}
