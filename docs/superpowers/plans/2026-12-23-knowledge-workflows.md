# 豆角知识库 B · 空间处理策略与轻量流程 Implementation Plan

> 实施版本为知识库 2.11.0。本文保留设计时的步骤、拟议接口和示例，实际模板、试跑约束与升级回退结果见[验收记录](../../../tests/reports/knowledge-2.11.0.md)。策略继承、试跑、同步和会话证据失效的修正见 [2.11.2 复审记录](../../../tests/reports/knowledge-2.11.2.md)。

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 让用户先预览一份资料将怎样处理，再把已验证的步骤复用于一个空间或一个来源，出错时只处理失败项。

**Architecture:** 保留本地收录、来源同步、AI 会话提炼三个执行入口。知识库控制器解析固定步骤和权限，各入口复用自己的任务、取消、审核与重试，设置页只管理策略。

**Tech Stack:** Rust、SQLite、dj-studio、dj-knowledge、现有 dj-knowledge 文档提取器、API 3 GPUI Kit。

## Global Constraints

- 这是待评审的修改方案。本次只交付文档。实施、分派子任务、提交、推送和发行均按用户后续授权执行。
- 以豆角 2.x 主工作树 `550ad50`、知识库插件 `2.10.1` 为评审基线。实施前核对 [AGENTS.md](../../../AGENTS.md)、[项目规范](../../../CONTRIBUTING.md)、[架构说明](../../../ARCHITECTURE.md)、[UI 规范](../../UI.md) 与 `build.ps1`，有其他任务的改动时逐块隔离。
- 保持 Win32 宿主、签名共享运行时与插件边界。控制器管理业务，API 3 窗口复用 GPUI Kit 和 `kit::more`，模型与场景配置仍归应用设置。不得引入 Electron、WebView2 或内置浏览器。
- 仅用独立临时配置、合成资料、固定向量、模拟模型及回环服务验证。禁止访问真实用户库、密钥、线上项目及 1.x 实例。
- 定时同步保持现有增量语义，新增流程不允许静默调用模型、自动公开、因发现分歧自动暂停旧版或自动删除来源。策略不能替用户授权。保留现有私密会话提炼规则，以及来源转为私密、撤权或失效时对旧资料的保护与撤回。
- 文中的数值上限明确标为现有值或建议初值。验收项均为目标。各任务先写回归，再最小改动，复跑后单独审查差异。仅在获准提交后按任务拆分提交，不夹带工作树其他变更。

---

## 产品范围

[总方案与第一批验收](2026-12-23-knowledge-retrieval.md)解决找全原文、摘要和引用。本篇解决同一类资料反复导入时如何少操作、少返工。B1 可在临时库独立试验，B2 写入来源和位置时复用 A1–A2 的版本数据，B3 可独立验证补建向量。B4 需 B1–B2，B5 可独立交付。

**用户只需选一次处理规则。** 普通用户保留原流程。需要重复操作的用户在“知识库设置 → 处理策略”选择空间与模板，先用一个样本试跑，再保存。数据来源页可覆盖默认模板。无需新增主导航、节点编辑器、通用脚本、分支语言或调度服务。

### 页面草图

```text
知识库设置  /  处理策略
空间         工作 ▾                当前规则   继承默认
模板         项目资料 ▾            适用来源   Jira、Confluence
处理方式     按来源结构分段         描述、正文、评论分别处理
重复资料     相同跳过，变更送审     人工改动保留
AI 整理      关闭 ▾                可选择“手动运行时询问”
公开问答     仅审核发布后可用       私密资料保持私密
语义索引     提醒补建 ▾            也可选“仅全文”
执行时间     由数据来源管理         查看已有计划
             [试跑一条]  [保存到工作空间]  [恢复继承]
```

| 位置 | 最少增加的操作 | 反馈 |
| --- | --- | --- |
| 收录与审核 → 文件确认 | 查看解析预览、仅本次调整 | 可搜正文 / 仅保留链接 / 跳过 / 被阻止，显示原因、首中末样段、目标空间和是否需要模型 |
| 数据来源 → 编辑来源 | 继承空间设置或选适用模板。沿用原来的启用、周期、评论、附件和凭证设置 | 显示最终生效规则，以及哪些开关受来源或私密策略限制 |
| 数据来源 → 最近一次运行 | 沿用同步预览、立即运行、取消，新增“查看明细”“重试失败项” | 区分已跳过、待审核、已阻止、失败、已取消，按阶段过滤。明细列表自动续载 |
| 知识库设置 → 索引 | 查看本范围覆盖、补建缺失、显式全量重建 | 分开显示“全文可用”和“语义覆盖 6/7 段”，失败保留原有有效索引 |
| AI 会话 → 提炼 | 复用原选择与确认，展示将处理的会话、提炼建议和需核对项 | 原有私密路径独立，公开资料仍走审核 |
| 资料管理 → 关系操作 | 记录分歧、确认冲突并暂停旧资料、确认替代 | 展示双方标题、版本、日期、受影响引用，先明确后果再执行 |

### 例子 · 项目来源的一次运行

用户给“工作”选“项目资料”，关联已有 Jira 来源。假设定时同步发现 10 项，其中 7 项未变、1 项新增、1 项变更、1 项超时。结果页显示“跳过 7、待审核 2、失败 1”，不推进该轮游标。点击重试时只重新获取失败的 1 项，不重发已成功项。成功后新增一条待审记录，游标由下一次完整成功的增量扫描推进。旧发布版继续可查。用户审核发布后全文生效，若开启提醒则显示可补建的语义片段数。整个定时过程没有模型调用。这个例子是目标行为。

### 文件边界

| 任务 | 建议改动 |
| --- | --- |
| B1 · 策略与试跑 | 新增 `crates/studio/src/processing.rs` 做类型，`crates/studio/src/{lib,capture,sources}.rs` 追加消息。新增 `plugins/knowledge-base/service/processing.rs` 解析规则。`plugins/runtime-service/src/studio.rs` 仅接线。`plugins/knowledge-base/service/capture/{mod,scan,storage}.rs` 分离纯读取。`plugins/knowledge-base/ui/{options,capture,sources/editor}.rs` 显示表单和预览。 |
| B2 · 入库结构 | 新增 `crates/knowledge/src/segments.rs`、`crates/knowledge/tests/segments.rs`。`crates/knowledge/src/{lib,search,write,evidence}.rs`、`crates/knowledge/src/schema.sql` 管理位置。`plugins/documents/src/knowledge.rs` 返回结构化提取结果。`plugins/knowledge-base/service/sources/{http,jobs,local}.rs` 提供来源边界。 |
| B3 · 语义补建 | `crates/knowledge/src/vector.rs`、`crates/knowledge/tests/vector.rs`、`crates/knowledge/src/records/browse.rs` 计算缺失与覆盖。`plugins/knowledge-base/service/query.rs`、`crates/studio/src/lib.rs`、`plugins/knowledge-base/ui/options.rs` 提供独立操作。 |
| B4 · 固定模板与运行记录 | `plugins/knowledge-base/service/sources/{mod,jobs,tests}.rs`、`plugins/knowledge-base/service/agents/{mod,claims,publication,tests}.rs`、`plugins/knowledge-base/service/capture/mod.rs` 复用各自执行入口。`plugins/knowledge-base/ui/{sources,sources/review,agents,capture}.rs` 展示运行明细。 |
| B5 · 分歧与生效 | `crates/knowledge/model/src/records.rs`、`crates/knowledge/src/records/{organize,relations}.rs`、`crates/knowledge/src/records/schema.sql`、`crates/knowledge/tests/records.rs`、`plugins/knowledge-base/ui/records/actions.rs`、`plugins/knowledge-base/ui/conversation.rs`。 |

## B1 · 先做空间默认值、严格限制和单条试跑

- [ ] 在 `crates/studio/src/lib.rs` 导出 `pub mod processing;`。在 `crates/studio/src/processing.rs` 写下测试。运行 `cargo test --locked -p dj-studio policy_stays_within_grants`，确认尚无解析接口。

```rust
#[test]
fn policy_stays_within_grants() {
    use Recipe::*;
    assert_eq!(choose(None, None, None), Legacy);
    assert_eq!(choose(Some(Document), Some(Project), None), Project);
    assert_eq!(choose(Some(Document), Some(Project), Some(Legacy)), Legacy);
    assert!(!may_send(Trigger::Timer, true, true, true, false));
    assert!(!may_send(Trigger::Preview, true, true, true, false));
    assert!(!may_send(Trigger::Manual, true, true, true, true));
    assert!(!may_send(Trigger::Manual, true, true, false, false));
    assert!(may_send(Trigger::Manual, true, true, true, false));
}
```

- [ ] 实现最小类型和纯判定。顺序为本次覆盖 → 来源覆盖 → 空间默认 → 保留现有方式。单独的“继承”用 `None` 表示。来源、空间、用户授权、模型绑定与当前资料资格只可进一步收紧。控制器独立重新判定，不能信任窗口传来的权限布尔值。

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Recipe { Legacy, Document, Project, Conversation }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Trigger { Preview, Manual, Timer }

pub fn choose(space: Option<Recipe>, source: Option<Recipe>, once: Option<Recipe>) -> Recipe {
    once.or(source).or(space).unwrap_or(Recipe::Legacy)
}

pub fn may_send(trigger: Trigger, ask: bool, enabled: bool, consent: bool, blocked: bool) -> bool {
    trigger == Trigger::Manual && ask && enabled && consent && !blocked
}
```

- [ ] B1 先开放“继承”和“制度文档”。项目资料及会话提炼到 B4 接线完成才可选择。来源不适用模板时，明确显示“本来源不适用，沿用原方式”，保留原设定，不静默启用其他策略。对新模板，`enabled` 来自全局、插件与来源能力的交集，`consent` 仅来自本次确认，`blocked` 包含私密、敏感、取消、已切库、版本变化和未通过现有动作检查。定时和试跑都不进入模型。
- [ ] 在当前库创建可选策略表。仅存稳定标识和有限选项，不存模型、密钥、路径、提示词、任务授权或任意脚本。建议默认关闭 AI，语义索引只提醒。老库无行表示保留现状，恢复继承时按期望版本删除当前覆盖。使用条件写入防止两个窗口互相覆盖，冲突时提示刷新。

```sql
CREATE TABLE IF NOT EXISTS kb_policy(
    owner TEXT NOT NULL CHECK(owner IN ('space','connector')),
    owner_key TEXT NOT NULL,
    rev INTEGER NOT NULL CHECK(rev > 0),
    recipe TEXT NOT NULL CHECK(recipe IN ('legacy','document','project','conversation')),
    ask_ai INTEGER NOT NULL CHECK(ask_ai IN (0,1)),
    remind_vector INTEGER NOT NULL CHECK(remind_vector IN (0,1)),
    PRIMARY KEY(owner,owner_key)
) WITHOUT ROWID;
```

- [ ] 空间键沿用 `record_spaces.name`。在 `crates/knowledge/src/records/organize.rs` 的 `Edit::Space` 删除分支同时解除该空间的策略绑定，不修改既有资料。分类改名不改变空间策略。来源使用库内连接器 ID 和配置修订校验。移库或从副本恢复时清空试跑与临时授权，即使 `source_library.scope` 随 `VACUUM INTO` 被复制，也要重新核验当前目录和配置。策略不得改变原来的定时启用状态。
- [ ] 试跑只接收控制器已扫描的 `token + index` 或现有同步预览中已取得的资料，窗口不传任意路径。来源只有元数据时显示“只能预览字段，尚未获取正文”，不暗中拉取远程附件。返回最多首、中、末 3 个去重样段，建议每段最多 300 字。以下是选样函数及单测。

```rust
fn samples(n: usize) -> Vec<usize> {
    if n == 0 { return Vec::new(); }
    let mut v = vec![0, n / 2, n - 1];
    v.dedup();
    v
}
#[test]
fn preview_is_bounded() {
    assert!(samples(0).is_empty());
    assert_eq!(samples(1), vec![0]);
    assert_eq!(samples(2), vec![0,1]);
    assert_eq!(samples(10000), vec![0,5000,9999]);
}
```

- [ ] 从 `capture::read_document` 提取无写入的本地解析路径。复用 `entry.check()`、文件哈希、原提取器与资源限制。预览禁止走会写档案、附件、历史或 `Op::Sync` 的分支。切文件、取消或切库即丢弃样本。真正收录时重新检查文件、策略修订和权限，变化时强制重新预览。未保存表单也可试跑，不提前保存设置。
- [ ] 运行 `cargo test --locked -p dj-studio policy_stays_within_grants` 和 `cargo test --locked --release -p dj-plugin-service --no-default-features --features knowledge preview_is_bounded`。服务测试前按 A 的验证命令设置公钥。在预建临时库上对比试跑前后 `entries`、`revisions`、`chunks`、`vectors`、收录历史、游标、附件目录与模拟请求计数，要求全部不变。切库和同路径换文件后旧令牌失效。单独审查授权和零写入。


## B2 · 收录前展示真实分段和解析限制

- [ ] 将 `segments` 注册为 `dj_knowledge::segments`，在 `crates/knowledge/tests/segments.rs` 建立可复用边界测试。运行 `cargo test --locked -p dj-knowledge --test segments`，预期缺少切段函数。

```rust
use dj_knowledge::segments::windows;

#[test]
fn bounded_windows_keep_offsets() {
    let s = format!("{}😀末", "中".repeat(600));
    let ranges = windows(&s, 600, 480);
    assert_eq!(ranges.len(), 2);
    assert_eq!(&s[ranges[0].clone()], "中".repeat(600));
    assert!(s[ranges[1].clone()].ends_with("😀末"));
    assert_eq!(ranges[1].start, 480 * 3);
    assert!(windows("", 600, 480).is_empty());
}
```

- [ ] 先按来源拆成语义块，再在单个过长块内调用下列公共函数。把局部位置加上原始块的字节起点。试跑和建索引共用相同函数和策略版本。不可将为展示拼接的标题或表头当作正文偏移量。

```rust
pub fn windows(text: &str, size: usize, step: usize) -> Vec<std::ops::Range<usize>> {
    assert!(step > 0 && step <= size);
    let mut bytes: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    bytes.push(text.len());
    let n = bytes.len() - 1;
    let mut out = Vec::new();
    for first in (0..n).step_by(step) {
        let last = first.saturating_add(size).min(n);
        out.push(bytes[first]..bytes[last]);
        if last == n { break; }
    }
    out
}
```

| 来源 | 首版分段规则 | 可展示的位置 |
| --- | --- | --- |
| Markdown、提取得到标题的文档、Confluence | 按已有标题路径和段落切分。相邻短段在同一标题下合并，超长段回退到 600 字窗口、480 字步长。代码块内不认标题 | 标题路径、段序和发布版原文 |
| Jira | 工单号、状态等字段独立于描述和评论。评论按现有同步开关获取，保留顺序。工单当前状态只来自同版结构化字段 | 工单号、字段 / 描述 / 评论序号。无远端时间时只显示同步时间 |
| Excel | 按工作表和整行分组。确认首行为列名后才作为表头上下文复用。以读取器给出的区域起始行加实际行偏移计算行号 | 工作表、原始起止行。表头与正文分别锚定，无法辨认表头时不猜 |
| PDF、纯文本 | 有可靠页边界才按页切。无页边界按段落与窗口处理。无文字层提示需要 OCR | 真实页码或段序。缺页码时不估算 |
| AI 会话 | 只处理原有选择范围内可用的用户与助手消息，区分请求、建议、已确认事实和待核对内容 | 会话与轮次，保留原有私密限制 |

- [ ] `plugins/documents/src/knowledge.rs` 保持旧提取路径，给知识库新增一条有类型的提取结果。状态限定为可搜正文、仅链接、无文字、超限、格式不支持、解析失败、被阻止。扫描常规文件的现有 100 MiB、提取文本的 512 KiB、知识正文的 2 MiB 分别提示。受阻文件仍禁止收录。仅链接须明确选择保存，允许按名称定位，排除其占位文字进入回答、摘要和向量。
- [ ] 将标题、工作表行号等位置与 `(id,version,rule_rev,ordinal)` 绑定。附表只存坐标和短标签，不复制正文。`search::index` 写 FTS 时保存对应区间，FTS 行号仅作当前索引映射，重建后重算并核对原文。引用位置不依赖该映射。旧数据维持原切段，用户选择重建时按资料事务替换，失败保留旧映射。
- [ ] 复跑 `cargo test --locked -p dj-knowledge --test segments` 和 `cargo test --locked -p dj-documents --bin dj-knowledge`。用两个同名标题、代码中的井号、跨块表格、第一条数据在第 7 行的表、空 PDF、损坏文件及超过 512 KiB 的输出，逐项核对预览与实际位置。失败原因不能全部变成“仅链接”。

## B3 · 补建缺失向量与全文重建分开

- [ ] 在 `crates/knowledge/tests/vector.rs` 复用现有 `publish` 帮助函数，增加以下用例。运行 `cargo test --locked -p dj-knowledge --test vector add_one_embeds_one`，先确认缺少增量接口。

```rust
#[test]
fn add_one_embeds_one() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut k = Knowledge::open(dir.path())?;
    publish(&mut k, &"旧".repeat(1300))?;
    let key = "stub";
    assert_eq!(k.rebuild_vectors(key, |s| Ok(vec![vec![1.,0.]; s.len()]))?, 6);
    publish(&mut k, "新增条款 K37B")?;
    let f = dj_knowledge_model::records::Facets::default();
    let n = k.fill_vectors(key, &f, |texts| {
        assert_eq!(texts, ["手册\n新增条款 K37B"]);
        Ok(vec![vec![0.,1.]])
    })?;
    assert_eq!(n, 1);
    assert_eq!(k.vector_count(key)?, 7);
    assert_eq!(k.fill_vectors(key, &f, |_| panic!("不应重复发送"))?, 0);
    Ok(())
}
```

- [ ] 增加 `Knowledge::fill_vectors(&mut self, key: &str, scope: &Facets, embed: impl FnMut(&[String]) -> anyhow::Result<Vec<Vec<f32>>>) -> anyhow::Result<usize>`，返回本次新增段数。抽取现有 `rebuild_vectors` 的可见版本枚举、`fingerprint`、`normalize` 与批处理。补建不调用 `pause_index(false)`，不先删除向量。全文暂停时提示用户手动处理，补建不得擅自恢复全文。
- [ ] 首版保留向量旧格式和输入构造，按字符起点、300 字窗口、240 字步长、每批 8 段枚举当前范围预期集合。下列查询检查单段。已存在但维度或输入规则不兼容时标为需要重建，禁止新旧向量混算。生成区、仅链接及新规则不兼容的旧向量不能参与证据，先排除并提示用户按需重建。将来更改向量切分时纳入新索引格式版本，不能直接重新解释旧 `start`。

```sql
SELECT length(v.embedding)
FROM vectors v JOIN eligible e ON e.id=v.id AND e.published=v.version
WHERE v.model=?1 AND v.id=?2 AND v.version=?3 AND v.start=?4;
```

- [ ] `IndexStatus` 补充范围内预期段数、有效段数、缺失数和不可用原因。覆盖率按有效集合与预期集合的交集计算，分母为零显示“无可索引原文”。`records/browse.rs` 不再凭第一段存在推断全文覆盖。用户确认本批范围、段数、模型和目标服务后才允许发出请求。新发布只标待补建，不自动联网。
- [ ] 首版按批使用现有写事务保护，在外发前、批次之间和提交前核验库、模型配置、授权、取消和版本。拒绝混合维度、非有限数、数量不匹配。失败批次回滚，已完成批和未变向量可继续使用。显式全量重建仍保留原失败回滚语义。已发出的请求无法撤回。另测长请求与来源同步的写锁等待，未经验证不把模型调用直接移出权限保护区。
- [ ] 复跑 `cargo test --locked -p dj-knowledge --test vector`。断言 6+1 场景只发送 1 段、再次补建发送 0 段。补测撤回、换模型、停用、取消、断网、第二批失败、维度变化、仅链接和仅限一个空间。已有有效向量不得因补建失败消失，其他空间不参与发送。

## B4 · 固定模板、运行明细和失败重试

### 开放三种模板

| 模板 | 触发方式 | 固定执行顺序 | 停止点 |
| --- | --- | --- | --- |
| 制度文档 | 本地文件、文件夹、手动重新同步 | 扫描 → 类型检查 → 解析与分段预览 → 查重 → 用户确认 → 原文入库 → 待审 | 文件变化、私密、解析异常或仅链接时明确提示。发布后更新全文，按策略提示补向量 |
| 项目资料 | 现有 Jira / Confluence 来源的手动预览、立即同步或已启用的计划 | 增量列表 → 按外部 ID 和修订查重 → 取变化项 → 结构提取 → 保存原文及版本 → 待审 | 定时到待审为止。来源缺失沿用现有保护，不能把一次局部扫描视为删除依据 |
| 会话提炼 | 用户选定 AI 会话，沿用既有确认和任务队列 | 选择范围 → 现有隐私检查 → 逐步提炼 → 对照证据 → 显示建议 → 人工确认 | 证据不足保留待核对。新模板没有自动发布权。旧私密自动流程与公开知识隔离 |

- [ ] 在 `plugins/knowledge-base/service/sources/tests.rs` 追加定时和游标用例。以 A 的公钥初始化方式运行 `cargo test --locked --release -p dj-plugin-service --no-default-features --features knowledge retry_is_partial`。新增判断前预期缺少函数。

```rust
#[test]
fn retry_is_partial() {
    assert!(!jobs::finish_cursor(true, false, false, 0));
    assert!(!jobs::finish_cursor(false, true, false, 0));
    assert!(!jobs::finish_cursor(false, false, true, 0));
    assert!(!jobs::finish_cursor(false, false, false, 1));
    assert!(jobs::finish_cursor(false, false, false, 0));
}
```

- [ ] 在 `sources/jobs.rs` 对旧判断加一层明确的重试语义。失败重试重建仅含失败外部 ID 的计划，禁止进入全量缺失标记分支。修订有变化时转回增量预览。完整扫描才允许沿用现有 `mark_missing` 规则。模型整理失败但原文已保存时，单列“整理未完成”，不得将原文再次入库。

```rust
pub(super) fn finish_cursor(retry: bool, partial: bool, truncated: bool, failures: usize) -> bool {
    can_advance(partial || retry, truncated, failures)
}
```

- [ ] 为现有任务增加明细，和 `connector_runs` 汇总分开。沿用 `Job::gate`、`cancel`、`tick`、`Run::Timer` 的 `Mode::Incremental` 与空模型授权。来源、文件收录、会话提炼分别保留既有任务所有权。窗口只提交运行号和条目号，控制器复核当前库、来源、配置修订和执行权。

```sql
CREATE TABLE IF NOT EXISTS kb_run_item(
    run_id TEXT NOT NULL, item_no INTEGER NOT NULL,
    route TEXT NOT NULL CHECK(route IN ('file','connector','conversation')),
    connector INTEGER, external_id TEXT, input_digest BLOB NOT NULL,
    policy_rev INTEGER NOT NULL, source_rev INTEGER NOT NULL,
    step TEXT NOT NULL, status TEXT NOT NULL,
    attempt INTEGER NOT NULL DEFAULT 1, reason_code TEXT,
    entry_id INTEGER, entry_version INTEGER, updated_at INTEGER NOT NULL,
    PRIMARY KEY(run_id,item_no)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS kb_run_failures ON kb_run_item(run_id,status,item_no);
```

- [ ] 运行明细仅存库内记录编号、受限外部 ID、指纹、时间和枚举原因。不得复制正文、请求、密钥、会话内容、绝对路径或模型授权。建议每个来源最多保留最近 30 个已结束批次，进行中不清理。运行记录只服务于诊断，删除记录不影响查重。
- [ ] 沿用 `crates/knowledge/src/write.rs` 的 `source + reference` 及 `source_hash` 规则。来源修订决定是否需要拉取，规范化后的内容和元数据决定是否产生新版本。策略修订可触发重新分段，不能单独触发正文新版本。重试前先查 `entries`、`connector_items` 与已保存版本。现有 `record` 通过两个连接分别执行收录和来源映射，崩溃可能发生在两次写入之间。重启时先核对来源与内容指纹，已写入的只补齐映射，人工改动冲突转待核对。来源转为私密时优先沿用旧版保护和引用撤回，不能被查重短路。
- [ ] 同一来源同一时间只允许一个活动任务。执行中变更来源、停用、撤权、切库或取消后停止下一次外发和提交。重启将遗留“运行中”改成“已中断”。文件无有效扫描凭据时要求重新选择，模型步骤重试要重新确认。401、403 和授权变化转“需重新授权”，不后台重试。清单不完整、任务中断或获取失败禁止推进游标。
- [ ] 复跑单测和 `cargo test --locked --release -p dj-plugin-service --no-default-features --features knowledge`。扩展 `timer_obeys_plugin_switch_and_fetches_only_changed_revisions` 的回环样例，模拟 7 未变、2 成功、1 超时，断言第二轮只取 1 项。另在保存正文后、写来源映射前注入一次中断，恢复后不新增重复版本。以 `agents/tests.rs` 验证取消、提炼有分歧、撤回来源和私密自动路径。审查重试前后请求列表与游标。

## B5 · 记录分歧与暂停旧资料分开

- [ ] 在 `crates/knowledge/tests/records.rs` 使用现成的 `setup`、`doc`、`change`、`apply` 和 `get`。运行 `cargo test --locked -p dj-knowledge --test records review_note_keeps_publication`，预期缺少两个新动作。

```rust
#[test]
fn review_note_keeps_publication() {
    let (_dir, mut k) = setup();
    let old = doc(&mut k, "绩效规则", "工作");
    change(&mut k, &old, Action::Publish);
    let pending = doc(&mut k, "绩效规则讨论稿", "工作");
    let f = Facets::default();
    let before = k.scoped_dialog(None, "绩效规则", None, &f, None).unwrap().chat.unwrap();
    apply(&mut k, &[&pending, &old], Edit::NoteDisagreement).unwrap();
    assert!(!get(&mut k, &old).paused);
    assert!(get(&mut k, &pending).published.is_none());
    assert_eq!(k.scoped_search("绩效规则", 0, None, &f).unwrap().total, 1);
    assert_eq!(k.handle(Op::Chat { id: before.id }).unwrap().chat.unwrap().turns.len(), 1);
    apply(&mut k, &[&pending, &old], Edit::ClearDisagreement).unwrap();
    assert!(!get(&mut k, &old).paused);
    apply(&mut k, &[&pending, &old], Edit::Link(Relation::Conflict)).unwrap();
    assert!(get(&mut k, &old).paused);
}
```

- [ ] `Edit` 末尾追加 `NoteDisagreement`、`ClearDisagreement`。在 `organize::apply` 通过既有版本校验后进入 `relations::apply` 的独立分支，复用两篇资料的状态检查。用升序资料 ID 规范化两侧并同时绑定各自版本。新增记录不覆盖已有关系，不改 `entries.paused`、不执行 `chat::revoke`，不写公开索引。

```sql
CREATE TABLE IF NOT EXISTS kb_disagreement(
    a INTEGER NOT NULL, av INTEGER NOT NULL, b INTEGER NOT NULL, bv INTEGER NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY(a,av,b,bv), CHECK(a < b),
    FOREIGN KEY(a,av) REFERENCES revisions(id,version) ON DELETE CASCADE,
    FOREIGN KEY(b,bv) REFERENCES revisions(id,version) ON DELETE CASCADE
) WITHOUT ROWID;
```

- [ ] “记录分歧”使用 `INSERT OR IGNORE`，反向选择不重复。解除只按相同版本对删除。任何一侧出现新版，原提示标“版本已变化”，不得在新版上自动沿用。私密、已移除和失效版本不展示跨资料内容。模型只可建议，不触发状态变更。
- [ ] 保留原“标记冲突”的暂停与撤回语义，按钮改为“确认冲突并暂停第二篇”。“取代旧版”仍须第一篇已经发布且可用。两项都显示将暂停的篇名和影响范围，需显式确认。解除关系后不自动恢复，历史暂停记录原样保留。
- [ ] 复跑 `cargo test --locked -p dj-knowledge --test records` 和 `cargo test --locked -p dj-knowledge`，确认新增动作保留旧问答，原冲突、替代、撤回、合并、撤销测试不变。用临时配置验证两份资料顺序对调、待审稿变更、撤销确认和私密切换。

## 发布条件与范围边界

- [ ] 按 [A 的验收和回滚命令](2026-12-23-knowledge-retrieval.md) 做完整签名包回归。给 `tests/perf/knowledge14.py` 增加策略保存、重置继承、文件变化、失败重试和只读定位场景，验证设置窗口关闭仍按已保存策略工作。试跑和正式执行要标注区别，确认页列出将写入、将跳过及需要手动处理的项。
- [ ] 每批可独立停止。禁用新模板后沿用原来源配置，取消本次待执行项，保留已入库的原文与审核历史。回退包不能自动恢复运行中的任务或外发权限。新增附表留存到新版本再验证，禁止回退时删除用户数据。
- [ ] 落地后先统计试跑与实际解析一致数、重复版本数、失败重试成功数、人工点击数、无授权请求数和语义补建发送段数。重试不重复写入、定时不新增模型请求、未审核资料不进入公开问答三项必须全部成立。
- [ ] 当出现多个真实流程需要条件分支、跨插件动作、人工节点后续跑，并且固定模板无法表达时，才单独评审可视化编排。按项目架构决策原则先给出实例、原型、收益、权限边界与回退方式。只为增加模板或切分策略时继续在知识库内扩展。
