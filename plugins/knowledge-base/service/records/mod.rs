//! Trusted management actions. Neither the worker nor the MCP endpoint receives them.
use super::{safe_source, Studio};
use anyhow::{ensure, Result};
use dj_studio::{records::Op, selection, Update};
use std::path::Path;

impl Studio {
    pub(crate) fn record_action(&mut self, op: Op) -> Result<Update> {
        self.library.ensure_ready()?;
        let view = match op {
            Op::Refresh => self.kb.records(Default::default())?,
            Op::Restore { id, version } => {
                let current = self
                    .kb
                    .handle(dj_knowledge::Op::Open { id })?
                    .selected
                    .ok_or_else(|| anyhow::anyhow!("资料不存在"))?;
                self.kb.record_edit(
                    Default::default(),
                    vec![(id, current.version)],
                    dj_studio::records::Edit::RestoreVersion(version),
                )?;
                return Ok(Update::Knowledge(Box::new(
                    self.kb.handle(dj_knowledge::Op::Open { id })?,
                )));
            }
            Op::Browse(query) => self.kb.records(query)?,
            Op::Apply {
                query,
                selected,
                edit,
            } => {
                let publish = matches!(
                    &edit,
                    dj_studio::records::Edit::Act(dj_knowledge::Action::Publish)
                );
                let mut view = self.kb.record_edit(query, selected.clone(), edit)?;
                if publish && self.remind_vectors(&selected) {
                    view.notice
                        .push_str(" · 可在知识库设置检查语义覆盖并补建缺失片段");
                }
                view
            }
            Op::Export { selected, target } => {
                let path = Path::new(&target);
                safe_source(path)?;
                let content = self.kb.export_records(&selected)?;
                self.files.save_as(path, &content)?;
                return Ok(Update::Notice(format!(
                    "已导出 {} 篇发布版资料",
                    selected.len()
                )));
            }
            Op::Assist {
                query,
                selected,
                selection: binding,
            } => {
                ensure!(
                    super::capture::prefs(&self.root)?.ai,
                    "归类与关系判断已关闭，请先在知识库设置开启 AI 辅助"
                );
                let scene = if selected.len() == 1 {
                    "classify"
                } else {
                    "relation"
                };
                ensure!(
                    self.ai.view().chat(scene).map(selection).as_ref() == Some(&binding),
                    "模型已变更，请重新确认本次发送"
                );
                self.kb
                    .record_assist(query, selected, |prompt| self.ai.chat(scene, prompt))?
            }
        };
        Ok(Update::Records(Box::new(view)))
    }
}
