// Script de fábrica do Neoveg — Adicionar timecode às mídias.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Aplica o efeito nativo "Timecode" em todas as mídias de vídeo do MediaPool
// que ainda não possuem esse efeito (execução idempotente em um único passo
// de Desfazer).

using System;
using ScriptPortal.Vegas;

public class EntryPoint
{
    private const string TimecodeId = "Timecode";

    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null)
        {
            return;
        }

        PlugInNode tcNode = vegas.VideoFX.FindChildByUniqueID(TimecodeId)
            ?? vegas.VideoFX.FindChildByName(TimecodeId);
        if (tcNode == null)
        {
            vegas.ShowMessage("Adicionar timecode: efeito 'Timecode' não encontrado em Vegas.VideoFX.");
            return;
        }

        int added = 0;
        int alreadyHad = 0;
        using (new UndoBlock("Adicionar timecode às mídias"))
        {
            foreach (Media media in vegas.Project.MediaPool)
            {
                if (media == null || media is Subclip || !media.HasVideo())
                {
                    continue;
                }
                if (HasTimecode(media.Effects))
                {
                    alreadyHad++;
                    continue;
                }
                media.Effects.Add(new Effect(tcNode));
                added++;
            }
        }

        if (added == 0 && alreadyHad == 0)
        {
            vegas.ShowMessage("Adicionar timecode: nenhuma mídia de vídeo no projeto.");
        }
        else if (added == 0)
        {
            vegas.ShowMessage(string.Format(
                "Adicionar timecode: todas as {0} mídia(s) de vídeo já possuem timecode.",
                alreadyHad));
        }
        else
        {
            vegas.ShowMessage(string.Format(
                "Adicionar timecode: aplicado em {0} mídia(s) de vídeo.",
                added));
        }
    }

    private static bool HasTimecode(Effects effects)
    {
        if (effects == null)
        {
            return false;
        }
        foreach (Effect fx in effects)
        {
            if (fx?.PlugIn != null
                && string.Equals(fx.PlugIn.UniqueID, TimecodeId, StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }
        }
        return false;
    }
}
