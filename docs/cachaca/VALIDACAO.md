# Protocolo de validação — CACHAÇA

**Estado:** revisão R3 dos patches preparada; R4 corrige descoberta do Git no launcher e adiciona documentação e painel. Sem build Windows comprovada.

## Patches candidatos

| Patch | Origem | Finalidade | Estado |
| --- | --- | --- | --- |
| 01 | [#2327](https://github.com/skuza-oss/vodka/pull/2327) | Orçamento inválido de VRAM | A compilar |
| 02 | [#2260](https://github.com/skuza-oss/vodka/pull/2260) | Evitar CRC desnecessário | A compilar |
| 03 | [#2192](https://github.com/skuza-oss/vodka/pull/2192) | Evitar trabalho FSR em dispositivo removido | A compilar |
| 04 | [#2044](https://github.com/skuza-oss/vodka/pull/2044) | Reutilização de buffers | A compilar |
| 05 | [#2214](https://github.com/skuza-oss/vodka/pull/2214) | Reutilização de fila e notificações | A compilar |
| 06 | Adaptado de [#1745](https://github.com/skuza-oss/vodka/pull/1745) | Reserva de 4 GiB para disco | A compilar |
| Sombra | [#1604](https://github.com/skuza-oss/vodka/pull/1604) | Desoclusão, sombra duplicada e bordas | Conflitos; não integrado |

Nenhum patch garante a prevenção de todos os crashes. A causa do encerramento abrupto anterior continua indeterminada.

## Sequência de teste

1. Fechar o jogo normalmente. Comparar todos os perfis de save por data/slot, criar backup datado e conferir SHA-256. Não copiar por cima do perfil estável.
2. Registrar build, SHA do executável, driver, GPU, CPU, RAM, espaço, resolução e perfil. Usar dados/cache exclusivos de cada versão.
3. Compilar e rodar os testes; registrar erros em vez de desativar validações. Testar upstream limpo e experimental na mesma máquina.
4. Repetir uma rota de 120 s após aquecimento do cache: FSR Quality sem FG; depois FSR FG 2x; depois, se suportado, DLSS FG 2x em teste separado. Usar 30 FPS reais como referência.
5. Gravar clipe do carro em velocidade, nas mesmas condições de iluminação e câmera. Comparar a posição da sombra em quadros reais e interpolados. Não aplicar o PR de sombra sem rebase, auditoria e testes de shaders.
6. Registrar mediana FPS real, FPS apresentado quando efetivamente medido, 1% low, p99, VRAM, RAM e duração. Não inferir FPS apresentado apenas multiplicando o FPS real.
7. Validar missão, travessia em alta velocidade, transição de áreas e sessão longa. Para cada crash, guardar `.err`, `.log`, `.exit.txt`, eventos Windows e horário. Não atribuir automaticamente ao FG ou navegador.
8. Só promover uma build após validar saves e estabilidade. Manter o launcher estável independente.

O painel estático em `index.html` pode ser aberto localmente. Ele recebe medições manuais e analisa arquivos `.exit.txt` selecionados pelo usuário sem enviá-los a servidor. Não mede FPS em tempo real. Dados locais do navegador podem ser exportados em JSON.
