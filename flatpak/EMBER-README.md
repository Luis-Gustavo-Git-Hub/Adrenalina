# Adrenalina

Adrenalina mantém a lógica de controle do LACT e redesenha somente a GUI. A navegação fica no topo, a tela Home mostra sete métricas, e Tuning oferece presets e controles manuais. Licença MIT e avisos originais preservados.

O app ID `io.github.HawkofLight.EmberGPU` foi mantido para preservar a instalação e as configurações existentes; o nome exibido é **Adrenalina**. Ajuste o identificador e os nomes dos assets apenas se decidir publicar como um aplicativo separado.

## Compilar

```sh
cargo build --locked
cargo clippy --locked --workspace --all-targets -- -D warnings
```

O executável do Flatpak é `ember-gpu`, produzido por `cargo build --release -p lact-gui --bin ember-gpu`. O código do daemon está incluído para leitura e monitoramento em modo embutido; o protocolo não foi modificado.

## Serviço no host

O app abre sem o serviço e usa o daemon embutido para informações e monitoramento. Os controles de overclock, energia, presets de desempenho e ventoinha ficam indisponíveis nesse modo porque o sandbox não concede ao processo os privilégios do daemon de sistema.

Para controle completo, instale o Adrenalina como Flatpak do sistema e abra **Performance > Tuning > Instalar daemon pelo Flatpak**. O daemon é executado como root; por isso, a instalação recusa uma cópia Flatpak de usuário, cujos arquivos podem ser alterados sem privilégios. Após a confirmação do Polkit, registra e inicia `lactd.service` no host. A unit é gravada diretamente pelo processo privilegiado, sem arquivo temporário em `/tmp`. Feche e reabra o Adrenalina para conectar à instância do sistema. Não é instalado um segundo aplicativo gráfico.

O cliente procura `/run/lactd.sock`; o manifest expõe somente esse socket de controle de GPU. A permissão D-Bus `org.freedesktop.Flatpak` permite chamar `flatpak-spawn` para verificar dependências/processos do host, ler manifests de bibliotecas externas registradas, iniciar a instalação Steam correta, coletar diagnósticos e instalar o daemon quando solicitado. Essa ponte permite executar comandos no host; não equivale a um sandbox sem acesso ao host. A gravação da unit e a ativação exigem confirmação do Polkit. A configuração do daemon grava o usuário que autorizou a instalação como `daemon.admin_user`. A instalação não substitui uma unit `lactd.service` já existente e remove a unit nova se o serviço não iniciar. O instalador exige systemd ativo, Polkit e Bash; outros sistemas de init precisam de configuração manual do daemon. Para remover o serviço criado pelo Flatpak, execute `sudo systemctl disable --now lactd.service && sudo rm /etc/systemd/system/lactd.service && sudo systemctl daemon-reload` antes de desinstalar o Adrenalina; a unit aponta para os arquivos da instalação Flatpak de sistema.

## Gerar e instalar o Flatpak

`cargo-sources.json` é uma cópia do inventário offline do manifest oficial incluído neste checkout, gerado para este `Cargo.lock` pelo `flatpak-cargo-generator.py`. Para regenerar após atualizar o lockfile:

```sh
flatpak-cargo-generator.py Cargo.lock -o flatpak/cargo-sources.json
mkdir -p "$HOME/.cache/adrenalina-build"
flatpak-builder --disable-updates --keep-build-dirs --state-dir="$HOME/.cache/adrenalina-build/builder" --user --install --force-clean "$HOME/.cache/adrenalina-build/app" flatpak/io.github.HawkofLight.EmberGPU.yml
flatpak run io.github.HawkofLight.EmberGPU
```

Para distribuir um bundle local:

```sh
flatpak-builder --disable-updates --keep-build-dirs --state-dir="$HOME/.cache/adrenalina-build/builder" --repo="$HOME/.cache/adrenalina-build/repo" --force-clean "$HOME/.cache/adrenalina-build/app" flatpak/io.github.HawkofLight.EmberGPU.yml
flatpak build-bundle "$HOME/.cache/adrenalina-build/repo" "$HOME/Adrenalina.flatpak" io.github.HawkofLight.EmberGPU
```

Use sempre o mesmo `--state-dir`: o Flatpak Builder compara as etapas com o cache e refaz só o que mudou. `--keep-build-dirs` preserva os diretórios de compilação do Cargo para reaproveitar artefatos entre edições; `--disable-updates` evita buscar novamente referências Git já fixadas no manifest. Para atualizar fontes Git intencionalmente ou fazer uma compilação totalmente limpa, retire `--disable-updates` e apague o diretório de estado somente quando realmente quiser descartar o cache. Esse cache ocupa espaço adicional em disco.

O manifest usa GNOME 51, as extensões de compilação Rust/LLVM e Compat/toolchain i386. O daemon headless é executado no host pelo Flatbox, conforme a abordagem do [LACT oficial](https://github.com/ilya-zlobintsev/LACT/blob/master/flatpak/README.md). `Padrão` e `Balanceado` usam o modo Auto do driver; os demais usam Low, High e Manual. Após escolher um preset, clique em **Aplicar mudanças**. Uma captura real deve ser adicionada depois da validação em sessão gráfica, conforme [`docs/screenshots/`](../docs/screenshots/README.md).

Para a biblioteca, o manifest dá leitura às pastas padrão da Steam e separa a escrita em configurações, `userdata` e `compatibilitytools.d`. Heroic e os componentes gráficos têm diretórios de configuração graváveis específicos. Não há acesso amplo `home:ro`. Bibliotecas Steam em locais personalizados são descobertas pelo `libraryfolders.vdf`; seus manifests são lidos pela ponte com o host quando o disco não está acessível no sandbox. `~/mangologs:create` cria o diretório de registros na primeira abertura. **Baixar capas que faltam** fica desligado por padrão; capas válidas ficam no cache privado. `--share=network` também permite downloads de Proton/componentes solicitados pela pessoa. Consulte [compatibilidade e diagnóstico](../docs/ADRENALINA-COMPATIBILITY.md) para os requisitos de componentes nativos e as limitações dos runtimes.

## Saturação por software

Em GNOME, os ajustes por monitor usam a transformação de cor do Mutter e só ficam ativos quando a saída anuncia suporte. A página também instala a extensão `EmberGPU Saturation` em `~/.local/share/gnome-shell/extensions/`; o app a ativa e pode removê-la pelo mesmo módulo. A extensão observa a janela em foco e aplica perfis pelos AppID Steam configurados no detalhe do jogo, retornando ao valor global ao sair do jogo. Processos que não expõem AppID Steam usam o valor global. Em KDE Plasma 6, a página de telas oferece instalar/remover um efeito KWin no diretório do usuário; isso usa `flatpak-spawn` para chamar `kpackagetool6`, `kwriteconfig6` e `qdbus6` (ou o nome alternativo Qt 6), sem instalar arquivos como root. Jogos em tela cheia podem contornar efeitos do compositor. Veja [detalhes e limitações](../docs/SATURACAO-SOFTWARE.md).

A publicação no GitHub e a validação visual dependem de ferramentas e autenticação disponíveis na máquina de destino.
