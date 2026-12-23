# 豆角知识库 A · 检索、问答与引用 Implementation Plan

> 实施版本为知识库 2.11.0。本文保留设计时的步骤、拟议接口和示例，实际交付范围、前后对照读数与未验证项见[验收记录](../../../tests/reports/knowledge-2.11.0.md)。工单追问、摘要引用和旧资料原文判定的修正见 [2.11.2 复审记录](../../../tests/reports/knowledge-2.11.2.md)。

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 用户在指定范围找到的原文，在摘要、问答、继续提问和点击引用时都能对应到同一份可见的发布版。

**Architecture:** 在 dj-knowledge 内统一范围、证据选择和版本校验，结果列表仍按资料展示，问答按片段引用。知识库控制器持有短期检索凭据，窗口只能选择已返回的资料。

**Tech Stack:** Rust、SQLite FTS5、rusqlite、dj-knowledge-model、dj-studio、现有 GPUI 运行时。

## Global Constraints

- 这是待评审的修改方案。本次只交付文档。实施、分派子任务、提交、推送和发行均按用户后续授权执行。
- 以豆角 2.x 主工作树 `550ad50`、知识库插件 `2.10.1` 为评审基线。实施前核对 [AGENTS.md](../../../AGENTS.md)、[项目规范](../../../CONTRIBUTING.md)、[架构说明](../../../ARCHITECTURE.md)、[UI 规范](../../UI.md) 与 `build.ps1`，有其他任务的改动时逐块隔离。
- 保持 Win32 宿主、签名共享运行时与插件边界。控制器管理业务，API 3 窗口复用 GPUI Kit 和 `kit::more`，模型与场景配置仍归应用设置。不得引入 Electron、WebView2 或内置浏览器。
- 仅用独立临时配置、合成资料、固定向量、模拟模型及回环服务验证。禁止访问真实用户库、密钥、线上项目及 1.x 实例。
- 普通检索只允许 `eligible` 中的版本。所有消费位置重新校验可见性。私密查证原有独立路径、MCP 范围和历史撤回规则保持有效。
- 文中的数值上限明确标为现有值或建议初值。验收项均为目标。各任务先写回归，再最小改动，复跑后单独审查差异。仅在获准提交后按任务拆分提交，不夹带工作树其他变更。

---

## 一页决策

**推荐顺序为先把回答做对，再让入库变得可控，最后把重复操作保存成模板。** 用户仍可直接拖文件、同步工单、提问。默认流程无需创建工作流。两份计划共用下面这张交付表，可按行独立验收。

| 批次 | 用户能直接看到的变化 | 实施范围 | 可以停在这里的条件 |
| --- | --- | --- | --- |
| 1 · 可信检索与问答 | 限定空间后资料不再被别的空间挤掉。精确工单查无结果会明说。摘要取命中原句，引用能定位到当时版本。 | 本文 A0–A4，先做 A0–A1，作为首个可合入变更 | 文末条款、多条件、错号、撤回和待审新版本全部通过 |
| 2 · 可预览的入库 | 收录前可见解析结果、分段和仅链接原因。发布后显示语义覆盖，可单独补缺。 | [处理策略方案 B1–B3](2026-12-23-knowledge-workflows.md) | 本地试跑不留资料、不调用模型。6 个有效旧片段加 1 个新片段只发送 1 个 |
| 3 · 复用现有任务 | 选择项目资料、制度文档或会话提炼模板，可查看进度、处理失败项和审核分歧。 | [轻量流程 B4–B5](2026-12-23-knowledge-workflows.md) | 定时任务无新增外发、不越过人工审核、失败重试无重复版本 |

参考 [RAGFlow v1.1.0](https://github.com/infiniflow/ragflow/releases/tag/v1.1.0) 的[范围过滤](https://github.com/infiniflow/ragflow/blob/v1.1.0/internal/service/chunk/chunk.go#L283-L315)、[入库处理组件](https://github.com/infiniflow/ragflow/blob/v1.1.0/docs/guides/agent/ingestion_pipeline/understand_core_ingestion_pipeline_components.md)和[工作流](https://github.com/infiniflow/ragflow/blob/v1.1.0/docs/guides/agent/workflow_overview.md)。豆角保留现有 8 个主入口，不增加流程画布、通用脚本、跨插件调度、独立服务或强制联网依赖。

### 以一个问题贯穿验收

用户选“财务”空间，问“差旅住宿标准和报销期限是什么”。同一份已发布制度 v1 第一节写每晚 350 元，第六节写返程后七天，v2 仍待审核。

| 入口 | 目标交互 |
| --- | --- |
| 检索 | 只占一张卡片，显示“命中 2 处”，展开分别看到 350 元和七天。点“命中详情”可见范围、命中词、全文或语义、降级原因。 |
| 总结选中结果 | 按当前选中的已发布版本取这两段。选中内容过多时显示已取段数及遗漏提示，提供缩小选择。 |
| AI 问答 | “住宿限额为每晚 350 元 [1]，报销期限为返程后七天 [2]。”同篇允许两个独立编号。 |
| 点 [2] | 打开 v1 的只读原文，滚动并高亮第二段。v2 留在资料管理。若 v1 已撤回，提示“这条依据已失效，请重新检索”。 |
| 审核 | 新稿只进入待审。用户可以记录分歧，显式确认暂停或替代后才改变旧资料的效力。具体行为见 B5。 |

### 已验证的基线

2026-12-23 将 A1、A2、A3 的 6 个回归用例提取到临时 Rust 测试包，离线链接当前仓库的 `dj-knowledge` 和 `dj-knowledge-model`。全部编译成功，6 项均在预期断言处失败。说明这些用例能识别当前问题。实施后的目标是相同用例全部通过。

| 用例 | 当前实测 | 修改后要求 |
| --- | --- | --- |
| 指定空间查 nebula | 目标资料从 1 条降为 0 条 | 保持 1 条 |
| 只存在 KBDM-471 和 ZETA-472，查 KBDM-472 | 返回 2 条 | 0 条，不引用邻号 |
| 同一篇制度的标准和期限 | 引用中有 350 元，缺七天 | 两条原句都保留 |
| 同篇兼有关键词和语义命中 | 问答引用丢失 FIR456 | 保留语义命中的原句 |
| 长文末段检索摘要 | 发送给模拟模型的内容缺 JUNIPER42 | 摘要与转问答均保留文末依据 |
| 仅一条依据，模型返回 [9] | 展示了 [9] | 明确提示并展示可核验的原文 |

另用内存 SQLite 和合成资料检查了附表重复创建、4,432 条范围外干扰、空范围、暂停和向量过滤。提取纯函数后，8 项独立检查通过，覆盖编号、区间、定位、策略、采样、切段和游标。上述验证未接入实际窗口、在线模型或真实用户库，不能据此断言产品功能或性能已经改善。

### 改动地图

路径均相对于仓库根。表内只列建议落点，新增文件用“新增”标注。

| 任务 | 文件及职责 |
| --- | --- |
| A0 | `crates/knowledge/model/src/lib.rs` 修复既有测试构造。`crates/knowledge/tests/evidence.rs` 新增公共合成用例。 |
| A1 | `crates/knowledge/src/{scope,search,vector,chat,native,store}.rs` 共用范围与编号匹配。新增 `crates/knowledge/src/issue.rs`，`crates/knowledge/src/lib.rs` 注册。`plugins/knowledge-base/service/sources/{http,jobs}.rs` 固定 Jira 键。`plugins/knowledge-base/service/query.rs` 确定性请求跳过模型改写。`crates/knowledge/src/{lib,write}.rs` 和 `crates/knowledge/src/schema.sql` 同事务写入版本元数据。 |
| A2 | 新增 `crates/knowledge/src/evidence.rs`，在 `crates/knowledge/src/lib.rs` 注册。`crates/knowledge/src/{search,vector,chat,scope}.rs` 和 `crates/knowledge/src/schema.sql` 负责选段及保存来源。`crates/knowledge/src/records/{assist,organize}.rs`、`plugins/knowledge-base/service/sources/jobs.rs` 固化生成区间。 |
| A3 | `crates/knowledge/src/{scope,chat,native}.rs` 校验摘要和后续提问。新增 `crates/knowledge/model/src/markers.rs`，由 `crates/knowledge/model/src/lib.rs` 导出，`crates/knowledge/model/Cargo.toml` 与 `Cargo.lock` 复用现有 Markdown 解析依赖。`crates/studio/src/lib.rs`、`plugins/runtime-service/src/studio.rs`、`plugins/knowledge-base/service/{query,ops}.rs` 传送检索凭据。 |
| A4 | `crates/knowledge/src/schema.sql`、`crates/knowledge/src/chat.rs` 存取引用锚点。`plugins/knowledge-base/ui/{mod,conversation,filters,continuation}.rs`、`plugins/runtime-window/src/studio/mod.rs` 接入只读定位及命中详情。`tests/perf/knowledge14.py` 扩充窗口回归。 |

## A0 · 让回归基线可执行

- [ ] 在仓库根执行 `git status --short --branch` 和 `git rev-parse HEAD`。核对当前实际构建的 `dj-plugin-service` 的 `knowledge` feature 及 API 3 视图。不要覆盖已有远程协助等任务的修改。
- [ ] 执行 `cargo test --locked -p dj-knowledge-model`。前次评审中 `conflict_indices_are_checked` 构造 `Turn` 缺少 `retired`，报 E0063。若基线已修复，保留现有修复。先确认 `cargo test --locked -p dj-knowledge` 中原有测试均通过。
- [ ] 只补齐测试字段，保留原先重复冲突和越界断言。用以下构造替换测试中的旧构造。

```rust
let turn = Turn {
    retired: false,
    question: String::new(),
    created_at: 0,
    answer: "说明\n<!--CONFLICT:1->2|时间不同-->\n<!--CONFLICT:2->1|重复-->\n<!--CONFLICT:0->9|越界-->".into(),
    citations: (1..=2).map(|id| Citation {
        id, version: 1, title: String::new(), excerpt: String::new(),
    }).collect(),
};
```

- [ ] 复跑 `cargo test --locked -p dj-knowledge-model -p dj-knowledge`。要求模型测试可编译、原有断言不变。将此修复与检索行为改动分开审查。

## A1 · 过滤前置和 Jira 完整工单号

- [ ] 在 `crates/knowledge/tests/evidence.rs` 写入以下回归。下文该文件内的用例沿用这里的导入与 `publish`。

```rust
use anyhow::Result;
use dj_knowledge::{Action, Draft, Knowledge, Op};
use dj_knowledge_model::records::Facets;

fn publish(k: &mut Knowledge, name: &str, space: &str, body: String) -> Result<i64> {
    let item = k.handle(Op::Capture(Draft {
        title: name.into(), category: space.into(), body, ..Default::default()
    }))?.selected.unwrap();
    k.handle(Op::Change { id: item.id, action: Action::Publish })?;
    Ok(item.id)
}

#[test]
fn scope_precedes_limit() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let f = Facets { space: "目标".into(), ..Default::default() };
    let id = publish(&mut k, "使用说明", "目标", format!("{} nebula 正确记录", "说明".repeat(120)))?;
    for n in 0..8 {
        publish(&mut k, "nebula", "干扰", format!("{} {n}", "nebula ".repeat(38000)))?;
    }
    let result = k.scoped_search("nebula", 0, None, &f)?;
    assert_eq!(result.total, 1);
    assert_eq!(result.cards[0].id, id);
    let chat = k.scoped_dialog(None, "nebula", None, &f, None)?.chat.unwrap();
    assert_eq!(chat.turns[0].citations[0].id, id);
    Ok(())
}

#[test]
fn issue_miss_never_uses_neighbors() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let f = Facets { source: "jira".into(), ..Default::default() };
    for (reference, key) in [("900","KBDM-471"), ("901","ZETA-472")] {
        let source = "Jira-synthetic";
        k.handle(Op::Sync { source: source.into(), items: vec![Draft {
            title: format!("{key} 测试工单"), body: format!("工单 {key} 状态待验收"),
            category: format!("工作/Jira/{}", key.split_once('-').unwrap().0),
            reference: reference.into(), ..Default::default()
        }] })?;
        let id = k.by_source(source, reference)?.unwrap().id;
        k.handle(Op::Change { id, action: Action::Publish })?;
    }
    assert_eq!(k.scoped_search("kbdm-471", 0, None, &f)?.total, 1);
    for q in ["KBDM-472", "KBDM-472 的状态是什么？"] {
        assert_eq!(k.scoped_search(q, 0, None, &f)?.total, 0);
        let chat = k.scoped_dialog(None, q, None, &f, None)?.chat.unwrap();
        assert!(chat.turns[0].citations.is_empty());
    }
    Ok(())
}
```

- [ ] 执行 `cargo test --locked -p dj-knowledge --test evidence`。前次合成样本中 4,432 个范围外片段令目标命中从 1 变 0，缺失的工单产生 2 条近似引用。分别确认两项失败原因。

- [ ] 给 `scope.rs` 增加 `prepare_scope(db: &Connection, f: &Facets) -> Result<bool>`。返回值表示本次是否严格使用集合，集合为空时仍坚持过滤。先用现有 `Facets::accepts` 作为唯一判定，避免复制标签、分类层级、时间边界和来源规则。只在过滤路径创建连接内临时表，和读取在同一事务进行。复用连接时先清空，结束后清理，失败时回滚。无范围分支完全不引用临时表。A1 同时创建 A2 列出的 `kb_revision_info` 表，先只启用工单键。

```rust
fn prepare_scope(db: &Connection, f: &Facets) -> Result<bool> {
    anyhow::ensure!(!f.invalid_dates, "日期无效");
    if f.empty() { return Ok(false); }
    db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS kb_scope(
        id INTEGER NOT NULL, version INTEGER NOT NULL,
        PRIMARY KEY(id,version)) WITHOUT ROWID;
        DELETE FROM temp.kb_scope;")?;
    let mut scan = db.prepare("SELECT id,published FROM eligible")?;
    let mut add = db.prepare("INSERT INTO temp.kb_scope(id,version) VALUES(?1,?2)")?;
    let mut rows = scan.query([])?;
    while let Some(row) = rows.next()? {
        let (id, v): (i64, i64) = (row.get(0)?, row.get(1)?);
        if f.accepts(&store::eligible_card(db, id, v, false)?) {
            add.execute([id, v])?;
        }
    }
    Ok(true)
}
```

- [ ] 全文和向量查询都接受上述 `bool`。有范围时使用下面两条查询，全文参数为原有转义后的 MATCH 表达式，向量参数为模型指纹。保持无范围的原查询。Jira 精确查询也受相同范围约束。保留 `store::public` 消费时复核。全量扫描仅作为可验证的首版，记录 1 万资料的读次数与耗时，在读放大明显时改成单次批量读取元数据，并与 `accepts` 做集合等价测试。

```sql
SELECT c.entry,c.version,c.title,c.labels,c.terms,c.passage,bm25(chunks,4,2,1)
FROM chunks c JOIN eligible e ON e.id=c.entry AND e.published=c.version
JOIN temp.kb_scope s ON s.id=c.entry AND s.version=c.version
WHERE chunks MATCH ?1 ORDER BY 7,c.entry,c.rowid LIMIT 4096;

SELECT v.id,v.version,v.start,v.embedding
FROM vectors v JOIN eligible e ON e.id=v.id AND e.published=v.version
JOIN temp.kb_scope s ON s.id=v.id AND s.version=v.version WHERE v.model=?1;
```

- [ ] 在 `issue.rs` 提取完整键。输入做 ASCII 大小写归一，保留连字符和数字全串，拒绝半个键、下划线前后缀和多个不同键被拼在一起。下列函数只给出候选，下一步决定是否切换模式。

```rust
fn issue_keys(q: &str) -> std::collections::BTreeSet<String> {
    q.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-')))
        .filter(|s| s.split_once('-').is_some_and(|(p, n)| {
            p.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && p.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                && !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())
        }))
        .map(str::to_ascii_uppercase).collect()
}
```

| 条件 | 行为 |
| --- | --- |
| 明确筛选 Jira 或明确以工单提问 | 单个完整键直接查询当前范围内已发布 Jira 的结构化键。新入库从连接器响应 `key` 保存至版本元数据。旧版只允许从该来源的已发布标题首个完整词恢复，核对已知项目。不拿可变化的最新同步字段覆盖旧版键。 |
| 未筛选来源，出现范围内已知 Jira 项目前缀，问题为纯编号或询问状态、负责人等工单属性 | 自动精确模式，在结果处显示“按工单号”，允许用户切回“全文相关资料”。其他来源中的正文提及仅放入用户主动展开的相关资料。 |
| 同键多站点、有多个键 | 展示来源供选择或提示逐个查询，暂停自动归纳。明确非 Jira 范围、产品型号、普通自然语言沿用现有检索。 |
| 精确模式未找到 | 明示“当前范围没有已发布的 KBDM-472”。检索和问答均给 0 项。跳过语义扩展、问题改写、上一轮引用及对话摘要回填，不发送模型请求。 |

- [ ] 统一 `scope::find`、`store::list` 的公开搜索分支、`chat::evidence` 及 `assisted_followup`。在控制器发起向量或改写请求前先做确定性判定。暂停索引时保留原禁用语义。精确匹配不受 4,096 名额截断。
- [ ] 复跑 `cargo test --locked -p dj-knowledge --test evidence`，再跑 `cargo test --locked -p dj-knowledge`。补测空集后再查全库、日期边界、标签全部匹配、跨站同号、正文仅提及编号、旧会话追问“刚才 KBDM-472 呢”、待审版改名、暂停与撤回。要求目标命中为 1，错号引用和错号模型调用均为 0。单独评审范围 SQL、工单规则及性能读数。

## A2 · 同一份资料保留互补段落，区分原文和生成内容

- [ ] 在 `crates/knowledge/tests/evidence.rs` 追加两个用例。正文首尾跨过当前的固定切段窗口。

```rust
#[test]
fn two_passages_one_document() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let body = format!("差旅报销标准，住宿限额每晚350元。{}差旅报销期限为返程后七天。",
                       "普通条款。".repeat(240));
    let id = publish(&mut k, "财务制度", "财务", body)?;
    let f = Facets::default();
    let q = "差旅报销标准和期限";
    assert_eq!(k.scoped_search(q, 0, None, &f)?.total, 1);
    let chat = k.scoped_dialog(None, q, None, &f, None)?.chat.unwrap();
    let refs = &chat.turns[0].citations;
    assert!(refs.iter().any(|c| c.id == id && c.excerpt.contains("350元")));
    assert!(refs.iter().any(|c| c.id == id && c.excerpt.contains("七天")));
    Ok(())
}

#[test]
fn hybrid_keeps_semantic_tail() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    publish(&mut k, "办事指南", "财务", format!(
        "报销流程见附件，以下为目录。{}差旅票据须在回程后七日内提交，凭证编码 FIR456。",
        "目录说明。".repeat(260)))?;
    k.rebuild_vectors("stub", |texts| Ok(texts.iter().map(|s|
        if s.contains("FIR456") { vec![1.,0.] } else { vec![0.,1.] }).collect()))?;
    let f = Facets::default();
    let v = Some(("stub", &[1.0f32, 0.0][..]));
    let chat = k.scoped_dialog(None, "报销", v, &f, None)?.chat.unwrap();
    assert!(chat.turns[0].citations.iter().any(|c| c.excerpt.contains("FIR456")));
    Ok(())
}
```

- [ ] 执行 `cargo test --locked -p dj-knowledge --test evidence`。预计第一个用例缺“七天”，第二个缺 FIR456。确认两条通道各自有候选后再改排序。
- [ ] 在 `evidence.rs` 定义原文位置。锚点使用已发布正文 UTF-8 字节区间，左闭右开。SQLite `substr` 和旧向量的 `start` 为字符位置，只在读取边界转换一次。切分前记录偏移，去除前后空白后相应收紧区间。

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span { id: i64, version: i64, lo: usize, hi: usize }

fn byte_at(text: &str, index: usize) -> Option<usize> {
    text.char_indices().map(|(i, _)| i)
        .chain(std::iter::once(text.len())).nth(index)
}

fn distinct(a: Span, b: Span) -> bool {
    if (a.id, a.version) != (b.id, b.version) { return true; }
    let shared = a.hi.min(b.hi).saturating_sub(a.lo.max(b.lo));
    let short = a.hi.saturating_sub(a.lo).min(b.hi.saturating_sub(b.lo));
    short > 0 && shared.saturating_mul(2) < short
}
```

- [ ] 让全文和向量先各保留同一发布版前 3 个候选。按通道内该文档第一次出现的名次沿用现有倒数排名融合 `1/(61+rank)`，每通道每文档只计一次。先取最多 4 篇各一段，再按新增命中词或互补的另一路命中补第二段。建议初值为每篇 2 段、问答共 6 段，每段最多 300 字，超过现有消息大小限制时先裁次选段。重叠达到短段一半或正文相同的候选合并。按得分、资料 ID、偏移量稳定排序。列表总数和自动续载仍按资料计数。
- [ ] 全文旧片段在目标发布版内精确查找，唯一匹配才产生位置，多次匹配时按原来的 600 字、步长 480 规则重新生成候选并核对。仍有歧义就显示“多处匹配”，不给虚假高亮。新分段由 B2 给出确定位置。向量沿用 300 字、步长 240 的读取约定，不将 FTS 行号当持久标识。
- [ ] 新的 Jira 键、生成区间和仅链接状态按发布版写入附表，来源任务写版本的同一事务内落库。字段来自受信任的解析或连接器结果。旧库先检查 `record_generated` 是否存在，再按 `(id,version)` 读取 `prefix` 字节数。`records::assist::raw` 按 head 取值的逻辑仅留给当前编辑，不用于问答。

```sql
CREATE TABLE IF NOT EXISTS kb_revision_info(
    id INTEGER NOT NULL, version INTEGER NOT NULL, issue_key TEXT,
    raw_start INTEGER NOT NULL DEFAULT 0 CHECK(raw_start >= 0),
    source_kind TEXT NOT NULL CHECK(source_kind IN ('original','mixed','generated','link','unknown')),
    PRIMARY KEY(id,version),
    FOREIGN KEY(id,version) REFERENCES revisions(id,version) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS kb_issue_key ON kb_revision_info(issue_key)
    WHERE issue_key IS NOT NULL;
```

- [ ] 将上表建表与键字段写入随 A1 一起交付。A2 启用另外两个字段。全文检索可命中生成摘要，卡片显示“AI 整理”。问答与检索摘要只从 `body.get(raw_start..)` 重新找原句，跨边界片段先截去生成区再计分。仅命中生成内容、仅链接、原文偏移损坏时提示“没有可核对的原文”。保留旧记录，不用“## AI 摘要”标题推断边界。无可靠标记的旧混合来源列为待核对，提供本地预览和人工确认。普通无生成历史的手写资料保持可用。用户手改生成区后不得沿用失效偏移。
- [ ] 用 `record_assist` 和 `Edit::Accept` 生成“三天 / ORCHID59”，真实正文为“七天 / SOURCE77”，发布后再加待审稿。查“审批周期是三天吗”要求送模片段含 SOURCE77、排除 ORCHID59。只查 ORCHID59 时不得将其列为事实依据。复跑 `cargo test --locked -p dj-knowledge`，审查同篇两段、原文优先、旧库和新旧版本用例。


## A3 · 从检索结果到摘要、追问和引用

- [ ] 在 `crates/knowledge/tests/evidence.rs` 增加下面的跨入口回归。

```rust
#[test]
fn digest_and_history_use_the_same_evidence() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let q = "报销截止日";
    let id = publish(&mut k, "测试制度", "财务", format!(
        "{}报销截止日为每月25日，受理编号 JUNIPER42。", "制度说明。".repeat(2600)))?;
    let f = Facets::default();
    let hits = k.scoped_search(q, 0, None, &f)?;
    let v = hits.cards[0].version;
    let t = k.summarize(q, &[(id, v)], |prompt| {
        assert!(prompt.contains("JUNIPER42"));
        Ok("每月25日 [1]".into())
    })?;
    assert!(t.citations[0].excerpt.contains("JUNIPER42"));
    let saved = k.promote(&t)?.chat.unwrap();
    assert!(saved.turns[0].citations[0].excerpt.contains("JUNIPER42"));
    k.handle(Op::Change { id, action: Action::Pause })?;
    assert!(k.promote(&t).is_err());
    Ok(())
}

#[test]
fn invalid_source_number_is_not_saved_as_support() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    publish(&mut k, "测试制度", "财务", "报销截止日为每月25日。".into())?;
    let f = Facets::default();
    let chat = k.scoped_dialog(None, "报销截止日", None, &f,
        Some(Box::new(|_| Ok("每月25日 [9]".into()))))?.chat.unwrap();
    for c in [chat.clone(), k.chat_page(chat.id, 0)?.chat.unwrap()] {
        let a = c.turns[0].visible_answer();
        assert!(!a.contains("[9]"));
        assert!(a.contains("引用编号无效"));
    }
    Ok(())
}
```

- [ ] 执行 `cargo test --locked -p dj-knowledge --test evidence`。旧版摘要取前 `12600 / 篇数` 字，模型看不到文末标记。仅 1 条引用时旧版仍会保存 [9]。
- [ ] 控制器为公开检索保存一份有界上下文。建议一次只保留最近一次查询的首批至多 `PAGE_SIZE` 篇及其位置，不额外缓存原文。首版沿用“总结前 N 篇”，允许在这个范围内勾选子集，提示实际选中篇数和摘录段数。新搜索、切库、策略变更、退出、权限失效均使凭据过期。条件相同的自动续载保持首批有效。只读的详情展开不清除待继续的摘要。

```rust
struct EvidencePage {
    nonce: u64,
    query: String,
    facets: dj_knowledge_model::records::Facets,
    model_key: Option<String>,
    library_epoch: u64,
    allowed: std::collections::BTreeMap<(i64, i64), Vec<(usize, usize)>>,
}

fn selected(page: &EvidencePage, nonce: u64, items: &[(i64, i64)]) -> bool {
    let unique: std::collections::BTreeSet<_> = items.iter().copied().collect();
    nonce == page.nonce && !items.is_empty() && items.len() == unique.len()
        && items.len() <= dj_knowledge_model::PAGE_SIZE
        && items.iter().all(|key| page.allowed.contains_key(key))
}
```

- [ ] 在 `dj_studio::Op`、`Update` 尾部追加专用变体，保持旧枚举序号。结果伴随不含路径、模型密钥和正文的页标识。窗口只回传页标识、勾选的 `(id,version)` 及经过确认的当前摘要模型绑定。`Op::Hybrid` 和 `Op::Knowledge(Op::List)` 的公开检索分支均建立此上下文。直接调用旧摘要接口时在受信任层按词与所选版本重新取证，禁用未绑定的窗口请求。复用已确认的语义查询结果，展开详情和续载不重复请求模型。
- [ ] 在同一事务中复核页、库、模型、授权、`Facets::accepts` 和每个 `store::public`。按选择顺序每篇先分配一条围绕命中的摘录，剩余额度再补第二段。总预算沿用 12,600 字，末段按 Unicode 字符边界裁切，任何摘录必须保留命中位置。无词浏览才允许取开头并标注“开头预览”。资料已失效时整次拒绝并提示刷新。模型确认文案显式给出服务、模型、篇数、段数、总字数上限。
- [ ] `Knowledge::promote` 取消 `starts_with` 约束。控制器持有的已验证摘要和位置一起消费，`Op::ContinueDigest` 成功或失败后清空。校验文档标题、版本、精确区间和实际摘录。兼容旧的无位置调用时，仅接受原文里唯一匹配的连续子串。禁止由窗口提交自造摘录。

```rust
fn matches_excerpt(body: &str, pos: Option<(usize,usize)>, excerpt: &str) -> bool {
    if excerpt.is_empty() { return false; }
    match pos {
        Some((lo, hi)) => body.get(lo..hi) == Some(excerpt),
        None => body.find(excerpt).is_some_and(|lo| body.rfind(excerpt) == Some(lo)),
    }
}
```

- [ ] 对普通模型回答及摘要统一检查编号。在 `crates/knowledge/model/Cargo.toml` 复用工作区已锁定的 `pulldown-cmark = { version = "0.13", default-features = false }`，刷新本包依赖项并审查锁文件差异。对 `visible_answer()` 的 Markdown 源范围扫描普通正文，跳过代码、转义、链接、图片与 HTML 注释，连续文本事件先按源码位置拼接。冲突注释仍走 `Turn::conflicts`。以下函数仅接受已识别出的方括号内纯数字串。

```rust
fn source_index(digits: &str, count: usize) -> Option<usize> {
    if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<usize>().ok()?.checked_sub(1).filter(|&n| n < count)
}
```

| 返回情况 | 保存和显示策略 |
| --- | --- |
| 正常编号 | 只将编号对应项标为“回答引用”，其余放“本次提供的其他资料”。同一编号重复引用只显示一张来源卡。 |
| 出现越界、0 或整数溢出 | 丢弃无法校验的模型正文，显示“引用编号无效，已展示原文摘录”，使用受信任的本地编号重建摘录。摘要也可回退到摘录。禁止静默重排成另一个编号或自动重发。 |
| 完全没有编号 | 标“未标注引用”，不把全部参考资料当成已引用。历史旧回答只在显示时标记，不批量改库。 |

- [ ] 无论模型是否标号，所有传入模型的片段仍写 `citations`，参与上下文的依赖写 `context_sources`。保留 `retired_turns` 行为。复跑 `cargo test --locked -p dj-knowledge-model -p dj-knowledge`。补查代码块、Markdown 链接、[0]、重复编号、无标号、冲突注释、失效页、私密模式和未标号资料被撤回后的追问。确认验证的是编号有效性，不能据此推断结论真实。


## A4 · 定位原句和解释命中

- [ ] 在 `crates/knowledge/src/evidence.rs` 放置下列测试。执行 `cargo test --locked -p dj-knowledge locate_repeated_text`，先确认未提供位置校验时编译失败。

```rust
#[test]
fn locate_repeated_text() {
    let body = "甲七天乙七天";
    assert_eq!(locate(body, Some((12, 18)), "七天"), Some((12, 18)));
    assert_eq!(locate(body, Some((13, 18)), "七天"), None);
    assert_eq!(locate(body, None, "七天"), None);
    assert_eq!(locate(body, None, "乙"), Some((9, 12)));
    assert_eq!(locate("已修改", Some((12, 18)), "七天"), None);
}
```

- [ ] 按 A3 的 `matches_excerpt` 校验位置。旧引用没有位置时只允许唯一命中。已知锚点校验失败时直接报失效，不换版本、不跳到第一次出现的位置。

```rust
fn locate(body: &str, pos: Option<(usize, usize)>, excerpt: &str) -> Option<(usize, usize)> {
    if !matches_excerpt(body, pos, excerpt) { return None; }
    let lo = match pos { Some((lo, _)) => lo, None => body.find(excerpt)? };
    Some((lo, lo + excerpt.len()))
}
```

- [ ] 由 `chat::save` 将锚点与原始 `citations` 在同一事务写入。序号从 1 起，与本轮输入顺序一致。读取时核对轮次、序号、资料版本、`revisions.digest`、摘录和字节区间。沿用旧表保留撤回逻辑。禁止将 SQLite 隐式行号用作跨重建的锚点。

```sql
CREATE TABLE IF NOT EXISTS kb_citation_pos(
    turn INTEGER NOT NULL REFERENCES turns(seq) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL CHECK(ordinal > 0),
    id INTEGER NOT NULL, version INTEGER NOT NULL, revision_digest BLOB NOT NULL,
    lo INTEGER NOT NULL CHECK(lo >= 0), hi INTEGER NOT NULL CHECK(hi > lo),
    PRIMARY KEY(turn,ordinal),
    FOREIGN KEY(id,version) REFERENCES revisions(id,version) ON DELETE CASCADE
) WITHOUT ROWID;
```

- [ ] 为当前会话视图附加按轮次与序号组织的位置数据，避免新增必填字段破坏旧 `Citation` 构造。定位使用现有 `Op::Citation { id, version }` 的公开读取路径，禁止再次 `Op::Open { id }` 切到 head。窗口改为只读原文面板，按 UTF-8 区间定位并转换为组件实际使用的索引单位，保留原会话滚动位置和未保存编辑。失效时停留在原页。旧记录重复匹配允许用户选位置。已撤回的旧问答按现有本机历史规则展示，关闭打开原文和继续引用动作。
- [ ] “命中详情”按需展开，只显示本次已授权范围、命中词、章节或行号、全文与语义各自排名、最终取段及省略原因。`self.query_embedding(id, &query).ok()` 改为区分未配置、未建索引、覆盖不全、调用失败与用户取消。失败时可明确降级全文，取消则终止。分数不显示为准确率，不展示其他空间候选计数、文件路径或凭证。
- [ ] 复跑 `cargo test --locked -p dj-knowledge`。在 `tests/perf/knowledge14.py` 的临时库中加入 v1 已发布、v2 草稿、重复中文段及含 emoji 的文本。对 v1 查看 → 定位 → 返回 → 撤回 → 再次定位截图，要求只读、位置正确、旧版失效提示明确且无新外发。保留原首批、末批、跨批、搜索切换与恢复断言。

## 两份方案共用的验收和回滚

### 实施后验证命令

在仓库根按顺序执行，各命令成功后再继续。运行依赖更新时先用 `cargo check --offline -p dj-knowledge-model` 生成所需的最小锁文件差异。独立插件构建只验证构建路径，实际窗口要用正确签名并新解压的完整包。新旧版比较必须保留相同机器上的上版包。

```powershell
$env:DJ_VERIFY_KEY = (cargo run --release --locked -q -p xtask -- public-key).Trim()
cargo test --locked -p dj-knowledge-model -p dj-knowledge -p dj-studio
cargo test --locked -p dj-documents --bin dj-knowledge
cargo test --locked --release -p dj-plugin-service --no-default-features --features knowledge
py -3 -B tests/ui-contract.py
./tests/native-split.ps1
$run = Join-Path 'build' ('kb-accept-' + [guid]::NewGuid().ToString('N'))
$out = Join-Path $run 'dist'
$unpack = Join-Path $run 'unpacked'
./build.ps1 -Plugin knowledge-base -OutputDirectory (Join-Path $run 'plugin')
./build.ps1 -UpgradeSample -OutputDirectory $out
py -3 -B tests/perf/archive.py $out $unpack --stable --base-only
$v = (Get-Content -Raw -LiteralPath 'release-version.txt').Trim()
$core = (Resolve-Path (Join-Path $unpack "Doujiao2-$v/dj-core.exe")).Path
py -3 -B tests/perf/knowledge14.py $core --screens (Join-Path $run 'knowledge')
py -3 -B tests/perf/rich.py $core --screens (Join-Path $run 'rich')
py -3 -B tests/perf/compact.py $core --screens (Join-Path $run 'compact')
py -3 -B tests/perf/views15.py $core (Join-Path $run 'all-views')
```

- [ ] 先在原流程和新流程使用同一批问题。建议固定 60 道合成题，按空间筛选、工单编号、多段事实、无答案、版本变更、来源冲突各 10 道。预先标记可用资料、版本、原句和应拒答的题。先用纯全文，再用固定向量，真实模型质量单列。
- [ ] 给出前五条命中正确证据的题数、多条件全部覆盖的题数、无答案误引数、可定位引用成功数及各自分母。另报 P50、P95、峰值内存、模型调用数和发送字数。A1–A4 的确定性样例必须全部通过，错误跨范围引用、失效引用继续发送和错号回填均为 0。性能只比较实测结果。
- [ ] 检查深浅主题、窄窗、列表自动续载、弹出收回、未保存保护、模型配置窗口关闭、权限撤销、切库和重启。升级与回滚按 `CONTRIBUTING.md` 用已保留的上版干净副本作为 `$before`，执行 `py -3 -B tests/perf/compat.py $before $core`。逐张检查截图。记录未覆盖的物理设备和外部模型。
- [ ] 新表一律增量创建，旧版本数据只读兼容。回退前停任务、清凭据、按插件包整体回退控制器与视图，保留原始资料、会话和历史暂停状态。在临时库完成“旧版写入 → 升级 → 新版写入 → 回退读取 → 再升级”验证。旧版仍有旧检索行为，不承诺回退后保留新功能。验证失败时停止分发，恢复升级前的测试副本。
- [ ] 实际变更接口或权限时同步 `ARCHITECTURE.md`、`CONTRIBUTING.md`、`README.md`、`docs/UI.md` 和新版本报告。发行时再按实际版本检查 `plugins/knowledge-base/app.json`、`native/src/bin/dj-core.rs` 和 `tests/perf/compat.py` 的版本断言，不修改历史报告。

**后续决策**　重排、知识图谱、项目知识页、扫描版深度 OCR 和通用流程画布不进入这三批。先看失败题究竟集中在取文、召回、排序还是生成。只有正确证据已进候选却长期排不到前面时，才值得用同一题集做重排对照。
