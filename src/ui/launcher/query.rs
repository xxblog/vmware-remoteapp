use crate::app::{AppFilterMode, ConfirmAction};
use crate::i18n;
use crate::model::{cmp_str_ignore_case, PublishedApp, VmRecord, VmRunState};
use std::collections::HashMap;

pub(super) const GRID_GAP: f32 = 12.0;
pub(super) const GRID_CARD_MIN_WIDTH: f32 = 224.0;
pub(super) const GRID_CARD_HEIGHT: f32 = 114.0;
pub(super) const LIST_ROW_HEIGHT: f32 = 54.0;

/// 轻量只读索引条目（仅 24 字节 Copy，彻底消除每帧克隆 VmRecord / PublishedApp）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LauncherEntryRef {
    pub vm_idx: usize,
    pub app_idx: usize,
    pub vm_state: VmRunState,
    pub vm_busy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EntryAction {
    Select {
        vm_idx: usize,
        app_idx: usize,
    },
    ToggleCheck {
        vm_idx: usize,
        app_idx: usize,
        checked: bool,
    },
    ToggleCheckAndSelect {
        vm_idx: usize,
        app_idx: usize,
        checked: bool,
    },
    Launch {
        vm_idx: usize,
        app_idx: usize,
    },
    Shortcut {
        vm_idx: usize,
        app_idx: usize,
    },
    Delete {
        vm_idx: usize,
        app_idx: usize,
    },
    TogglePin {
        vm_idx: usize,
        app_idx: usize,
    },
    CopyPath {
        vm_idx: usize,
        app_idx: usize,
    },
    CopyRdp {
        vm_idx: usize,
        app_idx: usize,
    },
    Edit {
        vm_idx: usize,
        app_idx: usize,
    },
}

/// 零分配大小写无关包含匹配（`needle_lower` 已预转为小写；ASCII 搜索词走零分配字节滑窗）
pub(super) fn contains_case_insensitive(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_lower.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle_lower.as_bytes();
        if n.len() > h.len() {
            return false;
        }
        return h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
    }
    if haystack.is_ascii() {
        return false;
    }
    haystack.to_lowercase().contains(needle_lower)
}

pub(super) fn matches_launcher_entry(
    pa: &PublishedApp,
    vm_name: Option<&str>,
    filter: AppFilterMode,
    q_lower: &str,
) -> bool {
    let match_filter = match filter {
        AppFilterMode::All => true,
        AppFilterMode::Pinned => pa.pinned,
        AppFilterMode::Recent => pa.last_launched_ts > 0,
    };
    if !match_filter {
        return false;
    }
    if q_lower.is_empty() {
        return true;
    }
    contains_case_insensitive(&pa.name, q_lower)
        || contains_case_insensitive(&pa.path, q_lower)
        || contains_case_insensitive(&pa.cmdline, q_lower)
        || vm_name
            .map(|n| contains_case_insensitive(n, q_lower))
            .unwrap_or(false)
}

pub(super) fn sort_launcher_entries(
    entries: &mut [LauncherEntryRef],
    vms: &[VmRecord],
    filter: AppFilterMode,
    sort_asc: bool,
) {
    entries.sort_by(|a, b| {
        let pa = &vms[a.vm_idx].published_apps[a.app_idx];
        let pb = &vms[b.vm_idx].published_apps[b.app_idx];
        if filter == AppFilterMode::Recent {
            pb.last_launched_ts
                .cmp(&pa.last_launched_ts)
                .then_with(|| cmp_str_ignore_case(&pa.name, &pb.name))
        } else {
            pb.pinned.cmp(&pa.pinned).then_with(|| {
                let ord = cmp_str_ignore_case(&pa.name, &pb.name);
                if sort_asc {
                    ord
                } else {
                    ord.reverse()
                }
            })
        }
    });
}

pub(super) fn count_pinned_and_unpinned(
    entries: &[LauncherEntryRef],
    vms: &[VmRecord],
) -> (usize, usize) {
    let mut pinned = 0usize;
    let mut unpinned = 0usize;
    for e in entries {
        if vms[e.vm_idx].published_apps[e.app_idx].pinned {
            pinned += 1;
        } else {
            unpinned += 1;
        }
    }
    (pinned, unpinned)
}

pub(super) fn step_selection_index(cur: Option<usize>, len: usize, down: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match (cur, down) {
        (None, true) => 0,
        (None, false) => len - 1,
        (Some(i), true) => (i + 1) % len,
        (Some(i), false) => {
            if i == 0 {
                len - 1
            } else {
                i - 1
            }
        }
    })
}

pub(super) fn compute_grid_metrics(avail_w: f32) -> (usize, f32) {
    let w = avail_w.max(220.0);
    let cols = ((w + GRID_GAP) / (GRID_CARD_MIN_WIDTH + GRID_GAP))
        .floor()
        .clamp(1.0, 4.0) as usize;
    let card_w = ((w - GRID_GAP * (cols as f32 - 1.0)) / cols as f32).floor();
    (cols, card_w)
}

pub(super) fn group_pairs_by_vm(
    pairs: impl IntoIterator<Item = (String, String)>,
) -> Vec<(String, Vec<String>)> {
    let mut by_vm: HashMap<String, Vec<String>> = HashMap::new();
    for (vid, al) in pairs {
        by_vm.entry(vid).or_default().push(al);
    }
    by_vm.into_iter().collect()
}

pub(super) fn build_delete_confirm_single(
    vm_id: String,
    alias: String,
    app_name: &str,
) -> ConfirmAction {
    let summary = if i18n::is_en() {
        format!("\"{}\"", app_name)
    } else {
        format!("「{}」", app_name)
    };
    ConfirmAction::DeleteApps {
        summary,
        groups: vec![(vm_id, vec![alias])],
    }
}

pub(super) fn build_delete_confirm_groups(
    groups: Vec<(String, Vec<String>)>,
    count: usize,
) -> ConfirmAction {
    let summary = if i18n::is_en() {
        format!("{} selected RemoteApps", count)
    } else {
        format!("已勾选的 {} 个 RemoteApp", count)
    };
    ConfirmAction::DeleteApps { summary, groups }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    fn mk_app(
        alias: &str,
        name: &str,
        path: &str,
        pinned: bool,
        ts: u64,
        cmd: &str,
    ) -> PublishedApp {
        PublishedApp {
            alias: alias.into(),
            name: name.into(),
            path: path.into(),
            icon_png_b64: None,
            pinned,
            last_launched_ts: ts,
            cmdline: cmd.into(),
        }
    }

    #[test]
    fn test_case_insensitive_search_and_compare() {
        assert!(contains_case_insensitive("Visual Studio Code", "studio"));
        assert!(contains_case_insensitive(
            r"C:\Tools\MyApp.EXE",
            "myapp.exe"
        ));
        assert!(!contains_case_insensitive("Notepad", "calc"));
        assert!(contains_case_insensitive("微信 WeChat", "微信"));
        assert!(contains_case_insensitive("微信 WeChat", "wechat"));
        assert!(!contains_case_insensitive("Notepad", "微信"));

        assert_eq!(cmp_str_ignore_case("alpha", "BETA"), Ordering::Less);
        assert_eq!(cmp_str_ignore_case("Beta", "alpha"), Ordering::Greater);
        assert_eq!(cmp_str_ignore_case("Code", "code"), Ordering::Equal);
        assert_eq!(cmp_str_ignore_case("微信A", "微信a"), Ordering::Equal);
    }

    #[test]
    fn test_filter_sort_and_section_counts() {
        let mut vm = VmRecord::from_vmx("Win10-办公".into(), r"D:\w10.vmx".into(), "Win10".into());
        vm.published_apps = vec![
            mk_app("c", "Chrome", r"C:\chrome.exe", false, 100, "--incognito"),
            mk_app("a", "alpha", r"C:\a.exe", true, 50, ""),
            mk_app("b", "Beta", r"C:\b.exe", false, 300, ""),
        ];
        let vms = vec![vm];

        assert!(matches_launcher_entry(
            &vms[0].published_apps[0],
            Some(&vms[0].name),
            AppFilterMode::All,
            "incognito"
        ));
        assert!(matches_launcher_entry(
            &vms[0].published_apps[0],
            Some(&vms[0].name),
            AppFilterMode::All,
            "办公"
        ));
        assert!(!matches_launcher_entry(
            &vms[0].published_apps[0],
            None,
            AppFilterMode::Pinned,
            ""
        ));
        assert!(matches_launcher_entry(
            &vms[0].published_apps[1],
            None,
            AppFilterMode::Pinned,
            ""
        ));

        let mut entries: Vec<LauncherEntryRef> = (0..3)
            .map(|app_idx| LauncherEntryRef {
                vm_idx: 0,
                app_idx,
                vm_state: VmRunState::Running,
                vm_busy: false,
            })
            .collect();

        // 默认排序：置顶优先 + 升序
        sort_launcher_entries(&mut entries, &vms, AppFilterMode::All, true);
        let names: Vec<&str> = entries
            .iter()
            .map(|e| vms[0].published_apps[e.app_idx].name.as_str())
            .collect();
        assert_eq!(names, vec!["alpha", "Beta", "Chrome"]);
        assert_eq!(count_pinned_and_unpinned(&entries, &vms), (1, 2));

        // 降序：置顶仍在最前，其余 Z-A
        sort_launcher_entries(&mut entries, &vms, AppFilterMode::All, false);
        let names_desc: Vec<&str> = entries
            .iter()
            .map(|e| vms[0].published_apps[e.app_idx].name.as_str())
            .collect();
        assert_eq!(names_desc, vec!["alpha", "Chrome", "Beta"]);

        // 最近启动：按时间戳降序
        sort_launcher_entries(&mut entries, &vms, AppFilterMode::Recent, true);
        let names_recent: Vec<&str> = entries
            .iter()
            .map(|e| vms[0].published_apps[e.app_idx].name.as_str())
            .collect();
        assert_eq!(names_recent, vec!["Beta", "Chrome", "alpha"]);
    }

    #[test]
    fn test_keyboard_step_grid_metrics_and_grouping() {
        assert_eq!(step_selection_index(None, 0, true), None);
        assert_eq!(step_selection_index(None, 3, true), Some(0));
        assert_eq!(step_selection_index(None, 3, false), Some(2));
        assert_eq!(step_selection_index(Some(2), 3, true), Some(0));
        assert_eq!(step_selection_index(Some(0), 3, false), Some(2));
        assert_eq!(step_selection_index(Some(1), 3, false), Some(0));

        assert_eq!(compute_grid_metrics(240.0), (1, 240.0));
        let (cols_wide, card_w_wide) = compute_grid_metrics(1200.0);
        assert_eq!(cols_wide, 4);
        assert!(card_w_wide > 280.0);

        let grouped = group_pairs_by_vm(vec![
            ("vm1".into(), "a".into()),
            ("vm2".into(), "b".into()),
            ("vm1".into(), "c".into()),
        ]);
        let map: HashMap<String, Vec<String>> = grouped.into_iter().collect();
        assert_eq!(map.get("vm1").unwrap().len(), 2);
        assert_eq!(map.get("vm2").unwrap(), &vec!["b".to_string()]);
    }
}
