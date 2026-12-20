use super::*;
use dj_studio::album::Op as AlbumOp;

impl Desktop {
    pub(super) fn album_people_view(&self, cx: &mut Ctx) -> Div {
        let a = &self.desk.album;
        let p = &self.desk.album_panel;
        let cur_gen = a.source_gen;
        let mut page = col().flex_none().gap_4();

        let idle_on = a.idle_face_scan;
        page = page.child(
            card()
                .flex_none()
                .gap_3()
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(title("人物与人脸识别"))
                        .child(badge(if a.face_model_ready {
                            "离线人脸模型已就绪 (SCRFD + ArcFace)"
                        } else {
                            "未安装人脸模型 · 请前往 设置 -> 相册本地模型 下载/导入"
                        }))
                        .child(div().flex_1())
                        .child(small(
                            cx,
                            "ppl-idle-toggle",
                            if idle_on { "闲时扫描：开" } else { "闲时扫描：关" },
                            idle_on,
                            move |s, _, cx| {
                                s.album_dispatch(AlbumOp::ToggleIdleFaceScan(!idle_on), cx);
                            },
                        )),
                )
                .child(hint("开启智能分析后可在闲时增量扫描。已有特征会自动整理，保留手动标记。手动重新分组时保存当前相册的阈值。")).child(hint(format!(
                    "未扫描照片 {} 张 · 尚未检出人脸 {} 张",
                    a.unscanned_faces, a.missing_faces_count
                )))
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(btn(cx, "ppl-scan", "全速增量扫描", true, move |s, _, cx| {
                            s.album_dispatch(
                                AlbumOp::ScanFaces {
                                    source_gen: cur_gen,
                                    only_missing: false,
                                },
                                cx,
                            );
                        }))
                        .child(btn(cx, "ppl-miss", "补扫未检出人脸", false, move |s, _, cx| {
                            s.album_dispatch(
                                AlbumOp::ScanFaces {
                                    source_gen: cur_gen,
                                    only_missing: true,
                                },
                                cx,
                            );
                        }))
                        .child(btn(cx, "ppl-recluster", format!("使用缓存重新分组 (阈值 {:.2})", p.cluster_threshold), false, move |s, _, cx| {
                            let threshold = s.desk.album_panel.cluster_threshold;
                            s.album_dispatch(AlbumOp::ReclusterCachedFaces { threshold }, cx);
                        }))
                        .child(small(cx, "ppl-th-down", "宽松 -0.05", false, |s, _, cx| {
                            s.desk.album_panel.cluster_threshold = (s.desk.album_panel.cluster_threshold - 0.05).max(0.30);
                            cx.notify();
                        }))
                        .child(small(cx, "ppl-th-up", "严格 +0.05", false, |s, _, cx| {
                            s.desk.album_panel.cluster_threshold = (s.desk.album_panel.cluster_threshold + 0.05).min(0.80);
                            cx.notify();
                        }))
                        .child(btn(cx, "ppl-reset", "清空自动标记再扫描", false, move |s, _, cx| {
                            s.confirm(
                                "将先为当前人物分组创建快照备份，然后清空非手动标记并重扫。继续？",
                                cx,
                                move |s, _, cx| {
                                    s.album_dispatch(AlbumOp::ResetAndRescanFaces { source_gen: cur_gen }, cx);
                                },
                            );
                        })),
                ),
        );

        // Create Person manually (AL-031 / AL-045)
        page = page.child(
            card()
                .flex_none()
                .gap_2()
                .child(title("新建人物 / 家庭成员"))
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(div().flex_1().child(kit::input(&p.person_name_input)))
                        .child(div().w(px(180.)).child(kit::input(&p.birthday_input)))
                        .child(small(
                            cx,
                            "ppl-new-fam",
                            "家庭成员",
                            p.person_is_family,
                            |s, _, cx| {
                                s.desk.album_panel.person_is_family =
                                    !s.desk.album_panel.person_is_family;
                                cx.notify();
                            },
                        ))
                        .child(btn(cx, "ppl-create", "新建人物", true, |s, w, cx| {
                            let name = s
                                .desk
                                .album_panel
                                .person_name_input
                                .read(cx)
                                .value()
                                .to_string();
                            let birthday = s
                                .desk
                                .album_panel
                                .birthday_input
                                .read(cx)
                                .value()
                                .to_string();
                            let is_family = s.desk.album_panel.person_is_family;
                            s.desk
                                .album_panel
                                .person_name_input
                                .update(cx, |i, cx| i.set_value(String::new(), w, cx));
                            s.desk
                                .album_panel
                                .birthday_input
                                .update(cx, |i, cx| i.set_value(String::new(), w, cx));
                            s.album_dispatch(
                                AlbumOp::CreatePerson {
                                    name,
                                    birthday,
                                    is_family,
                                },
                                cx,
                            );
                        })),
                ),
        );

        // People list
        let waiting =
            |x: &dj_studio::album::PersonView| !x.is_manual && !x.is_family && x.photo_count <= 1;
        let singles = a.people.iter().filter(|person| waiting(person)).count();
        let q = p.person_filter.read(cx).value().trim().to_lowercase();
        let mut plist = row().flex_wrap().gap_2();
        let mut shown = 0usize;
        for person in &a.people {
            let pid = person.id;
            if !q.is_empty() {
                if !person.name.to_lowercase().contains(&q) {
                    continue;
                }
            } else if p.show_review {
                if !a.face_review.iter().any(|(id, _)| *id == pid) {
                    continue;
                }
            } else if waiting(person) != p.show_singles {
                continue;
            }
            shown += 1;
            let active = a.active_person_id == Some(pid);
            let mut label_str = format!("{} ({})", person.name, person.photo_count);
            if person.is_family {
                label_str.push_str(" ★家庭");
            }
            plist = plist.child(btn(
                cx,
                format!("ppl-card-{pid}"),
                label_str,
                active,
                move |s, _, cx| s.album_dispatch(AlbumOp::SelectPerson(Some(pid)), cx),
            ));
        }
        page = page.child(
            card()
                .flex_none()
                .gap_2()
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(small(
                            cx,
                            "people-main",
                            format!("人物 · {}", a.people.len() - singles),
                            !p.show_singles && !p.show_review,
                            |s, w, cx| {
                                let p = &mut s.desk.album_panel;
                                p.show_singles = false;
                                p.show_review = false;
                                p.person_filter.update(cx, |i, cx| i.set_value("", w, cx));
                                cx.notify();
                            },
                        ))
                        .child(small(
                            cx,
                            "people-singles",
                            format!("单张待确认 · {singles}"),
                            p.show_singles,
                            |s, w, cx| {
                                let p = &mut s.desk.album_panel;
                                p.show_singles = true;
                                p.show_review = false;
                                p.person_filter.update(cx, |i, cx| i.set_value("", w, cx));
                                cx.notify();
                            },
                        ))
                        .child(small(
                            cx,
                            "people-suggestions",
                            format!("疑似重复 · {}", a.face_review.len()),
                            p.show_review,
                            |s, w, cx| {
                                let p = &mut s.desk.album_panel;
                                p.show_singles = false;
                                p.show_review = true;
                                p.person_filter.update(cx, |i, cx| i.set_value("", w, cx));
                                cx.notify();
                            },
                        ))
                        .child(
                            div()
                                .min_w(px(154.))
                                .flex_1()
                                .child(kit::search(&p.person_filter)),
                        ),
                )
                .when(shown == 0, |d| {
                    d.child(hint(if p.show_review {
                        "暂时没有需要合并的人物"
                    } else if singles > 0 {
                        "可切换到单张待确认，或按名称在全部分组中查找"
                    } else {
                        "暂无匹配的人物"
                    }))
                })
                .child(
                    col()
                        .max_h(px(178.))
                        .overflow_y_scrollbar()
                        .id(format!("people-{}-{}", p.show_review, p.show_singles))
                        .child(plist),
                ),
        );

        // Active Person detail & curation (AL-031..AL-034)
        if let Some(active_id) = a.active_person_id {
            if let Some(person) = a.people.iter().find(|x| x.id == active_id) {
                let mut merge_btns = row().flex_wrap().gap_1().child(hint("并入目标："));
                let suggestion = a
                    .face_review
                    .iter()
                    .find(|(id, _)| *id == active_id)
                    .map(|(_, other)| *other);
                let query = p.merge_filter.read(cx).value().trim().to_lowercase();
                for other in a.people.iter().filter(|x| {
                    x.id != active_id
                        && (if query.is_empty() {
                            Some(x.id) == suggestion || x.is_manual || x.is_family
                        } else {
                            x.name.to_lowercase().contains(&query)
                        })
                }) {
                    let oid = other.id;
                    let oname = other.name.clone();
                    merge_btns = merge_btns.child(small(
                        cx,
                        format!("ppl-mrg-{oid}"),
                        if suggestion == Some(oid) {
                            format!("建议核对 · {oname}")
                        } else {
                            oname.clone()
                        },
                        suggestion == Some(oid),
                        move |s, _, cx| {
                            s.confirm(
                                format!("将当前人物全部照片合并到「{oname}」？"),
                                cx,
                                move |s, _, cx| {
                                    s.album_dispatch(
                                        AlbumOp::MergePeople {
                                            target_id: oid,
                                            source_id: active_id,
                                        },
                                        cx,
                                    );
                                },
                            );
                        },
                    ));
                }

                let mut photos_grid = row().flex_wrap().gap_2();
                for ph in &a.active_person_photos {
                    photos_grid = photos_grid.child(self.album_photo_thumb(ph, 150.0, cx));
                }

                let sel: Vec<i64> = p.selected_ids.iter().copied().collect();
                page = page.child(
                    card()
                        .flex_none()
                        .gap_3()
                        .child(
                            row()
                                .flex_wrap()
                                .gap_2()
                                .child(title(format!("人物档案：{}", person.name)))
                                .when(!person.birthday.is_empty(), |d| {
                                    d.child(badge(format!("生日 {}", person.birthday)))
                                })
                                .child(div().flex_1())
                                .child(small(
                                    cx,
                                    "ppl-del",
                                    "删除人物分组",
                                    false,
                                    move |s, _, cx| {
                                        s.confirm(
                                            "删除人物分组（照片仍保留在图库中）？",
                                            cx,
                                            move |s, _, cx| {
                                                s.album_dispatch(
                                                    AlbumOp::DeletePerson(active_id),
                                                    cx,
                                                );
                                            },
                                        );
                                    },
                                )),
                        )
                        .child(
                            row()
                                .flex_wrap()
                                .gap_2()
                                .child(div().flex_1().child(kit::input(&p.rename_person_input)))
                                .child(btn(cx, "ppl-rename", "重命名", true, move |s, w, cx| {
                                    let name = s
                                        .desk
                                        .album_panel
                                        .rename_person_input
                                        .read(cx)
                                        .value()
                                        .to_string();
                                    s.desk
                                        .album_panel
                                        .rename_person_input
                                        .update(cx, |i, cx| i.set_value(String::new(), w, cx));
                                    s.album_dispatch(
                                        AlbumOp::RenamePerson {
                                            person_id: active_id,
                                            name,
                                        },
                                        cx,
                                    );
                                }))
                                .child(small(
                                    cx,
                                    "ppl-fam-toggle",
                                    if person.is_family {
                                        "取消家庭成员"
                                    } else {
                                        "设为家庭成员"
                                    },
                                    person.is_family,
                                    {
                                        let bday = person.birthday.clone();
                                        let next_fam = !person.is_family;
                                        move |s, _, cx| {
                                            s.album_dispatch(
                                                AlbumOp::SetPersonBirthday {
                                                    person_id: active_id,
                                                    birthday: bday.clone(),
                                                    is_family: next_fam,
                                                },
                                                cx,
                                            );
                                        }
                                    },
                                )),
                        )
                        .when_some(suggestion, |d, oid| {
                            if let Some(other) = a.people.iter().find(|x| x.id == oid) {
                                return d.child(
                                    row()
                                        .gap_2()
                                        .child(hint(format!(
                                            "可能与「{}」为同一人，查看后再决定是否合并。",
                                            other.name
                                        )))
                                        .child(small(
                                            cx,
                                            "review-other",
                                            "查看对方照片",
                                            false,
                                            move |s, _, cx| {
                                                s.desk.album_panel.merge_target_id =
                                                    Some(active_id);
                                                s.album_dispatch(
                                                    AlbumOp::SelectPerson(Some(oid)),
                                                    cx,
                                                );
                                            },
                                        )),
                                );
                            }
                            d
                        })
                        .when_some(p.merge_target_id.filter(|x| *x != active_id), |d, id| {
                            d.child(small(
                                cx,
                                "review-return",
                                "返回待核对人物",
                                false,
                                move |s, _, cx| {
                                    s.desk.album_panel.merge_target_id = None;
                                    s.album_dispatch(AlbumOp::SelectPerson(Some(id)), cx);
                                },
                            ))
                        })
                        .child(kit::search(&p.merge_filter))
                        .child(
                            col()
                                .max_h(px(108.))
                                .overflow_y_scrollbar()
                                .id("people-merge-list")
                                .child(merge_btns),
                        )
                        .when(!sel.is_empty(), |d| {
                            let sel_cover = sel[0];
                            let sel_add = sel.clone();
                            let sel_split = sel.clone();
                            d.child(
                                row()
                                    .flex_wrap()
                                    .gap_2()
                                    .p_2()
                                    .rounded(kit::radius())
                                    .bg(rgb(kit::tokens().selected))
                                    .child(badge(format!("已选 {} 张", sel.len())))
                                    .child(small(
                                        cx,
                                        "ppl-set-cover",
                                        "设第一张为封面",
                                        false,
                                        move |s, _, cx| {
                                            s.album_dispatch(
                                                AlbumOp::SetPersonCover {
                                                    person_id: active_id,
                                                    photo_id: sel_cover,
                                                },
                                                cx,
                                            );
                                        },
                                    ))
                                    .child(small(
                                        cx,
                                        "ppl-batch-add",
                                        "关联到该人物",
                                        true,
                                        move |s, _, cx| {
                                            s.album_dispatch(
                                                AlbumOp::AssignPhotosToPerson {
                                                    photo_ids: sel_add.clone(),
                                                    person_id: active_id,
                                                },
                                                cx,
                                            );
                                        },
                                    ))
                                    .child(div().w(px(160.)).child(kit::input(&p.split_name_input)))
                                    .child(small(
                                        cx,
                                        "ppl-split",
                                        "拆出为新人物",
                                        false,
                                        move |s, w, cx| {
                                            let new_name = s
                                                .desk
                                                .album_panel
                                                .split_name_input
                                                .read(cx)
                                                .value()
                                                .to_string();
                                            s.desk
                                                .album_panel
                                                .split_name_input
                                                .update(cx, |i, cx| {
                                                    i.set_value(String::new(), w, cx)
                                                });
                                            s.album_dispatch(
                                                AlbumOp::SplitPersonPhotos {
                                                    from_person_id: active_id,
                                                    photo_ids: sel_split.clone(),
                                                    new_name,
                                                },
                                                cx,
                                            );
                                        },
                                    )),
                            )
                        })
                        .child(photos_grid),
                );
            }
        }

        // Old cluster backup viewer & restore (AL-030)
        if !a.cluster_backups.is_empty() {
            let mut bks = col().gap_2();
            for bk in &a.cluster_backups {
                let bid = bk.id;
                bks = bks.child(
                    row()
                        .gap_2()
                        .child(badge(date(bk.created_at)))
                        .child(label(bk.summary.clone()).flex_1())
                        .child(small(
                            cx,
                            format!("bk-rest-{bid}"),
                            "恢复此旧分组",
                            false,
                            move |s, _, cx| {
                                s.confirm(
                                    "要恢复到快照中的人物和标记吗？这会撤回快照之后的手动修改，恢复前会备份当前分组。",
                                    cx,
                                    move |s, _, cx| {
                                        s.album_dispatch(AlbumOp::RestoreClusterBackup(bid), cx);
                                    },
                                );
                            },
                        )),
                );
            }
            page = page.child(
                card()
                    .flex_none()
                    .gap_2()
                    .child(title("历史人物分组备份"))
                    .child(bks),
            );
        }

        page.child(self.album_growth_view(cx))
    }
}
