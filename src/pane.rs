//! 把高风险文件收拢到项目树里的一个虚拟文件夹（Plugin API 1.21）。
//!
//! 0.3.0 起项目树上有徽标和备注，能看出「哪个文件有问题」，但文件仍然散在
//! 各自的目录里——想通读一遍这个项目的高风险点，只能一层层翻。
//! `project-view-provider` 允许插件在每个目录的直接子节点上做一次投影：
//! 把命中高风险的那些文件挪到一个叫「高风险文件」的虚拟文件夹下面。
//!
//! 三条约束决定了实现方式：
//!
//! 1. **这个 provider 不读文件**。宿主在展开每个目录时同步调用它，只给
//!    「这个目录的直接子节点」。所以分组依据来自上一次扫描的结果（`State`），
//!    而不是当场扫盘。
//! 2. **返回 `None` 表示不改**。没有高风险文件的目录一律返回 `None`，
//!    让原生顺序原样保留，避免整棵树被重排。
//! 3. **默认关闭**。这是 0.4 才放开的新接口，先让愿意用的人打开验证。

use std::collections::HashSet;

use openidea_plugin::project_view::{NativeNode, ProjectViewProvider, ProjectionKind, ProjectionNode};
use openidea_plugin::{Invocation, host};

use crate::Statistic;

/// 与 plugin.toml 的 `[[contributes.projectViewPanes]] id` 一致。
pub const PANE: &str = "statistic-risk";
/// 虚拟文件夹在这个原生父节点下的稳定 id。
const FOLDER_ID: &str = "jiusi.statistic.risk-folder";
/// 虚拟文件夹的标题。
const FOLDER_LABEL: &str = "高风险文件";

/// 通知宿主重算这个窗格。扫描结束后调用一次，否则树里还是旧的分组。
///
/// 失败是正常的（老版本 IDE 不认识这个窗格），忽略即可。
pub fn refresh() {
    let _ = host::refresh_project_view(PANE, None);
}

/// 把「相对路径 → 是否高风险」整理成一张查表。
///
/// 路径一律换成 `/` 分隔、去掉开头的 `./`：宿主给的是项目相对路径，
/// 但 Windows 上可能带反斜杠，直接比较会全部对不上。
pub fn risk_set(paths: &[String]) -> HashSet<String> {
    paths.iter().map(|p| normalize(p)).collect()
}

fn normalize(path: &str) -> String {
    let p = path.replace('\\', "/");
    let p = p.trim_start_matches("./").trim_start_matches('/');
    p.to_string()
}

/// 一个目录里的子节点怎么投影。
///
/// `children` 是宿主给的直接子节点（文件与子目录都可能混在里面），
/// `risky` 是高风险文件的相对路径集合。返回 `None` 表示「这个目录不用动」。
pub fn project(children: &[NativeNode], risky: &HashSet<String>) -> Option<Vec<ProjectionNode>> {
    let mut folder: Vec<ProjectionNode> = Vec::new();
    let mut plain: Vec<ProjectionNode> = Vec::new();

    for child in children {
        let is_risky = risky.contains(&normalize(&child.path));
        if is_risky {
            folder.push(ProjectionNode {
                id: child.id.clone(),
                parent: Some(FOLDER_ID.to_string()),
                kind: ProjectionKind::ExistingNode,
            });
        } else {
            plain.push(ProjectionNode {
                id: child.id.clone(),
                parent: None,
                kind: ProjectionKind::ExistingNode,
            });
        }
    }

    // 一个都没命中就完全不碰，保持原生顺序。
    if folder.is_empty() {
        return None;
    }
    // 只有一两个文件时插一个文件夹反而更绕：不如让它们留在原位。
    if folder.len() < 3 {
        return None;
    }

    let mut out = Vec::with_capacity(folder.len() + plain.len() + 1);
    // 虚拟文件夹放最前面，剩下的按原生顺序跟上。
    out.push(ProjectionNode {
        id: FOLDER_ID.to_string(),
        parent: None,
        kind: ProjectionKind::VirtualFolder {
            label: FOLDER_LABEL.to_string(),
            icon: None,
        },
    });
    out.extend(folder);
    out.extend(plain);
    Some(out)
}

impl ProjectViewProvider for Statistic {
    fn modify_children(
        &mut self,
        view_id: &str,
        _parent: &NativeNode,
        children: &[NativeNode],
        settings: &str,
        ctx: &Invocation<'_>,
    ) -> Option<Vec<ProjectionNode>> {
        if view_id != PANE || !enabled(settings) {
            return None;
        }
        let risky = self.risky_paths(ctx);
        if risky.is_empty() {
            return None;
        }
        project(children, &risky)
    }
}

/// 窗格的视图选项会以 JSON 传进来；没写就是开。设置面板里的开关在
/// `Settings` 里，这里是**窗格级**的临时开关，两者取与。
fn enabled(settings: &str) -> bool {
    let trimmed = settings.trim();
    if trimmed.is_empty() {
        return true;
    }
    match serde_json::from_str::<serde_json::Value>(trimmed) {
        Ok(v) => v
            .get("group")
            .and_then(|g| g.as_bool())
            .or_else(|| v.get("plain").and_then(|p| p.as_bool()).map(|p| !p))
            .unwrap_or(true),
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, path: &str) -> NativeNode {
        NativeNode {
            id: id.to_string(),
            path: path.to_string(),
            label: path.rsplit('/').next().unwrap_or(path).to_string(),
            kind: openidea_plugin::project_view::NodeKind::File,
        }
    }

    fn set(paths: &[&str]) -> HashSet<String> {
        risk_set(&paths.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn risky_files_are_collected_under_one_virtual_folder() {
        let children = vec![
            node("a", "src/a.rs"),
            node("b", "src/b.rs"),
            node("c", "src/c.rs"),
            node("d", "src/d.rs"),
        ];
        let risky = set(&["src/a.rs", "src/b.rs", "src/c.rs"]);
        let out = project(&children, &risky).expect("三个高风险文件应触发分组");
        // 一个虚拟文件夹 + 四个既有节点。
        assert_eq!(out.len(), 5);
        assert!(matches!(out[0].kind, ProjectionKind::VirtualFolder { .. }));
        assert_eq!(out[0].id, FOLDER_ID);
        assert_eq!(out[0].parent, None);
        let children_in_folder: Vec<_> = out[1..].iter().filter(|n| n.parent.is_some()).collect();
        assert_eq!(children_in_folder.len(), 3);
        assert!(children_in_folder.iter().all(|n| n.parent.as_deref() == Some(FOLDER_ID)));
        // 剩下的按原生顺序跟上，不带 parent。
        assert_eq!(out[4].id, "d");
        assert_eq!(out[4].parent, None);
    }

    #[test]
    fn a_directory_without_risky_files_is_left_alone() {
        let children = vec![node("a", "src/a.rs"), node("b", "src/b.rs")];
        assert!(project(&children, &set(&["other/x.rs"])).is_none());
    }

    #[test]
    fn one_or_two_files_do_not_justify_a_folder() {
        let children = vec![node("a", "src/a.rs"), node("b", "src/b.rs")];
        assert!(
            project(&children, &set(&["src/a.rs", "src/b.rs"])).is_none(),
            "少于三个文件时插文件夹反而更绕"
        );
    }

    #[test]
    fn windows_separators_still_match() {
        let children = vec![
            node("a", r"src\a.rs"),
            node("b", r"src\b.rs"),
            node("c", r"src\c.rs"),
        ];
        let risky = set(&["src/a.rs", "src/b.rs", "src/c.rs"]);
        assert!(project(&children, &risky).is_some(), "反斜杠路径应能对上");
    }

    #[test]
    fn empty_settings_mean_on() {
        assert!(enabled(""));
        assert!(enabled("{}"));
        assert!(enabled("not json"));
        assert!(!enabled(r#"{"group":false}"#));
        assert!(!enabled(r#"{"plain":true}"#));
        assert!(enabled(r#"{"group":true}"#));
    }

    #[test]
    fn the_pane_id_matches_the_manifest() {
        let manifest = include_str!("../plugin.toml");
        assert!(
            manifest.contains(&format!("id = \"{PANE}\"")),
            "窗格 id {PANE} 没在 plugin.toml 里声明"
        );
    }
}
