# Licenças de dependências

O Neoveg é distribuído sob `MIT OR Apache-2.0`. As dependências devem usar
identificadores SPDX da lista permitida do `AGENTS.md`. A verificação é feita
por `python tools/check_licenses.py` (portão de qualidade 4).

## Mudanças na lista permitida

- **2026-11-28: `MPL-2.0` entrou na lista**, por decisão do responsável pelo repositório, para viabilizar decodificadores como `symphonia-codec-aac` (AAC no Linux e no macOS, issue #11). A MPL-2.0 é um copyleft por arquivo: o Neoveg continua `MIT OR Apache-2.0`, mas quem distribui um binário com código MPL-2.0 precisa informar onde obter o código-fonte desses arquivos (MPL-2.0, §3.2), e alterações em arquivos MPL continuam sob MPL. O PR que adicionar a primeira dependência MPL-2.0 deve definir como o pacote distribuído aponta para esse código-fonte.
- **Primeira dependência MPL-2.0:** `symphonia-core` e `symphonia-codec-aac` `0.5.5` (AAC-LC no fallback em Rust puro). O pacote aponta para o código-fonte pela seção *Código de terceiros sob `MPL-2.0`* do `ATTRIBUTION.md`, que o `build_portable.py` já copia para `dist/`. Os crates são usados sem modificação.

## Exceções autorizadas

Decisão registrada em 2026-11-13 pelo responsável pelo repositório. Estas
licenças chegam de forma transitiva por dependências que o próprio `AGENTS.md`
exige (`eframe`) ou que mantêm a acessibilidade da interface (`accesskit`), e
não podem ser removidas por configuração de features.

| Licença | Pacotes | Caminho | Motivo |
|---|---|---|---|
| `BSL-1.0` | `clipboard-win`, `error-code` | `eframe` → `egui-winit` (feature `clipboard`, sempre ativa no desktop) | área de transferência do sistema |
| `Unicode-3.0` | `icu_*`, `litemap`, `potential_utf`, `tinystr`, `writeable`, `yoke`, `yoke-derive`, `zerofrom`, `zerofrom-derive`, `zerotrie`, `zerovec`, `zerovec-derive` | `eframe` → `egui-winit` (feature `links`) → `webbrowser` → `url` → `idna` | abertura de links |
| `Zlib` | `foldhash` | `accesskit` → `hashbrown` | acessibilidade (leitores de tela) |
| `Zlib` | `const_panic`, `konst`, `typewit` | `neoveg_scripting` → `netcorehost` → `fn-ptr` | ponte `.NET Host` (`Hostfxr`) para scripts C# (autorizada em 2026-11-13) |

Qualquer nova licença fora da lista exige nova decisão antes de entrar no
`Cargo.lock` (Regra da Casa 9).

## Substituições feitas

| Antes | Licença | Depois |
|---|---|---|
| `symphonia` | `MPL-2.0` | leitor WAVE/AIFF próprio, `claxon` (FLAC, `Apache-2.0`), `lewton` (Ogg Vorbis, `MIT OR Apache-2.0`), `puremp3` (MP3, `MIT OR CC0-1.0`) e Windows Media Foundation (`media::mf` para MP4/MOV/MKV/M4A/AAC) |

- `ffmpeg`/`ffprobe` nunca são linkados, empacotados ou distribuídos; servem exclusivamente como oráculos de teste externos e geradores de fixtures em `target/fixtures/` (`AGENTS.md` §2.3 e §3.4).
- No Windows, `M4A`/`AAC` e contêineres `MP4`/`MOV`/`MKV`/`WEBM`/`M4V`/`WMV`/`ASF` usam a fronteira FFI isolada do Windows Media Foundation (`media::mf`). Em Linux/macOS aguarda-se a integração às APIs nativas de mídia do SO com fallback próprio.
