# Adrenalina / EmberGPU

Adrenalina (EmberGPU) é um fork do [LACT](https://github.com/ilya-zlobintsev/LACT) para Linux, com foco em configuração da GPU, biblioteca de jogos e captura de tela e vídeo pelo GPU Screen Recorder.

## Baixar o aplicativo

Abra a aba **Actions** deste repositório, selecione uma execução bem-sucedida de **Build Adrenalina Flatpak** e baixe o artefato **Adrenalina-Flatpak**. Para instalar o arquivo baixado:

```sh
flatpak install --user ./io.github.HawkofLight.EmberGPU.flatpak
```

Os artefatos de cada execução ficam disponíveis por 14 dias. Se a instalação já existir, o Flatpak perguntará se deseja substituir ou atualizar a versão instalada.

## Código-fonte

O artefato **Adrenalina-source** contém um ZIP do código extraído e dos overlays usados naquela execução. Ele permite revisar exatamente o estado que foi compilado. O arquivo `adrenalina-source.tar.gz` no repositório é a fonte usada pelo workflow; overlays adicionais ficam em `.github/patches`.

## Compilação

A compilação oficial é feita pelo workflow **Build Adrenalina Flatpak**, que usa o manifest em `flatpak/io.github.HawkofLight.EmberGPU.yml`. Para gerar uma nova compilação, envie uma alteração para `main` ou execute o workflow manualmente na aba **Actions**.

## Projeto-base e licença

A interface e o controle de GPU derivam do LACT, distribuído sob a licença MIT. O GPU Screen Recorder é um componente separado e mantém sua própria licença GPL-3.0. Consulte os arquivos de licença incluídos no código-fonte para os termos aplicáveis a cada componente.
