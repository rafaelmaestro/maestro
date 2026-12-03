# Proposal

## Why

O pilar "Custos & Performance" (`custo`) existe na auditoria, mas o prompt (`audit::prompt`, `src/audit.rs:464`) não diz o que procurar nele: só nomeia o pilar. Na prática o Claude volta com achados genéricos de custo de infra e deixa passar o desperdício que está no código, como a mesma chamada HTTP feita várias vezes no mesmo fluxo, o mesmo evento consumido por dois handlers ou consultas em loop. Esses padrões são verificáveis no código e geram work items concretos.

## What Changes

- **Checklist de otimização no prompt da auditoria**, quando o pilar `custo` está marcado. Lista o que procurar:
  - a mesma chamada HTTP/gRPC/SDK feita mais de uma vez no mesmo fluxo ou request, que poderia ser feita uma vez e reaproveitada (variável, cache por request, memoização);
  - cliente HTTP/conexão criado por chamada em vez de reaproveitado (pool, keep-alive);
  - o mesmo evento/mensagem (Pub/Sub, fila, webhook) consumido ou processado mais de uma vez: dois subscribers fazendo o mesmo trabalho, reprocessamento sem idempotência, publicação duplicada;
  - N+1: chamada ou query dentro de loop que caberia em lote;
  - chamadas independentes feitas em série que poderiam ser paralelas;
  - leitura ou cálculo pesado repetido sem cache, e polling onde caberia evento.
- **Regra de evidência para esses achados:** o achado cita os dois (ou mais) pontos que repetem a chamada ou o consumo, com `arquivo:linha`, e diz no `impact` o custo estimado (chamadas por request, mensagens por evento).
- **Verificação adversarial:** o `verify_prompt` ganha os falsos positivos típicos desse tipo de achado (repetição intencional por retry ou consistência, cache já existente em outra camada, consumidores com propósito diferente).
- `docs/DESIGN.md` §11 registra o checklist no prompt documentado.
- Sem pilar novo, sem mudança no schema do achado, no relatório salvo ou na UI.

## Capabilities

### New Capabilities
- `code-audit`: o que a auditoria de código procura em cada pilar e como verifica os achados. Esta change cria o spec só com os requisitos do pilar de Custos & Performance; o resto da auditoria existente fica fora dele por enquanto.

### Modified Capabilities
<!-- nenhum spec existe ainda em openspec/specs/ -->

## Impact

- Código: `src/audit.rs` (`prompt` e `verify_prompt`, mais testes no `mod tests` do mesmo arquivo).
- Docs: `docs/DESIGN.md` §11.
- Custo por auditoria: o prompt cresce algumas linhas; a análise pode ler mais arquivos para seguir os fluxos, o que já está limitado pelo teto de `--max-budget-usd`.
- Sem dependência nova e sem mudança de dados persistidos (`.maestro/audits/*.json` continua igual).
