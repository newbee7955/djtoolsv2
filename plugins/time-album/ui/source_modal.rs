use super::*;
use dj_studio::album::{Op as AlbumOp, S3ProfileDraft, S3Provider, SourceKind};

impl Desktop {
    pub(super) fn album_source_modal(&self, cx: &mut Ctx) -> Div {
        let a = &self.desk.album;
        let p = &self.desk.album_panel;

        let mut local_list = col().gap_2();
        for src in &a.sources {
            let sid = src.id.clone();
            local_list = local_list.child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(badge(if src.kind == SourceKind::S3 {
                        "S3/云"
                    } else {
                        "本机"
                    }))
                    .child(label(format!("{} · {}", src.name, short(&src.location, 36))).flex_1())
                    .child(small(
                        cx,
                        format!("rm-src-{sid}"),
                        "移除",
                        false,
                        move |s, _, cx| {
                            let sid = sid.clone();
                            s.confirm(
                                "移除来源及其本地缓存索引？不会删除磁盘或云端原文件。",
                                cx,
                                move |s, _, cx| {
                                    s.album_dispatch(AlbumOp::RemoveSource(sid.clone()), cx);
                                },
                            );
                        },
                    )),
            );
        }

        let mut providers = row().flex_wrap().gap_1();
        for prov in [
            S3Provider::AwsS3,
            S3Provider::AliyunOss,
            S3Provider::TencentCos,
            S3Provider::Minio,
            S3Provider::CloudflareR2,
            S3Provider::Custom,
        ] {
            providers = providers.child(small(
                cx,
                format!("s3-prov-{prov:?}"),
                prov.label(),
                p.s3_provider == prov,
                move |s, _, cx| {
                    s.desk.album_panel.s3_provider = prov;
                    if matches!(prov, S3Provider::Minio | S3Provider::Custom) {
                        s.desk.album_panel.s3_path_style = true;
                    }
                    cx.notify();
                },
            ));
        }

        let mut saved_s3 = col().gap_2();
        for prof in &a.s3_profiles {
            let pid = prof.id.clone();
            let pid_conn = prof.id.clone();
            let pid_del = prof.id.clone();
            let prof_edit = prof.clone();
            saved_s3 = saved_s3.child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(badge(prof.provider.label()))
                    .child(
                        label(format!("{} · {}/{}", prof.name, prof.endpoint, prof.bucket))
                            .flex_1(),
                    )
                    .child(btn(
                        cx,
                        format!("s3-conn-{pid}"),
                        "挂载扫描",
                        true,
                        move |s, _, cx| {
                            s.desk.album_panel.show_source_modal = false;
                            s.album_dispatch(AlbumOp::ConnectS3Source(pid_conn.clone()), cx);
                        },
                    ))
                    .child(small(
                        cx,
                        format!("s3-ed-{pid}"),
                        "编辑",
                        false,
                        move |s, w, cx| {
                            let pan = &mut s.desk.album_panel;
                            pan.s3_editing_id = Some(prof_edit.id.clone());
                            pan.s3_provider = prof_edit.provider;
                            pan.s3_path_style = prof_edit.path_style;
                            pan.s3_fields["name"]
                                .update(cx, |i, cx| i.set_value(prof_edit.name.clone(), w, cx));
                            pan.s3_fields["endpoint"]
                                .update(cx, |i, cx| i.set_value(prof_edit.endpoint.clone(), w, cx));
                            pan.s3_fields["region"]
                                .update(cx, |i, cx| i.set_value(prof_edit.region.clone(), w, cx));
                            pan.s3_fields["bucket"]
                                .update(cx, |i, cx| i.set_value(prof_edit.bucket.clone(), w, cx));
                            pan.s3_fields["prefix"]
                                .update(cx, |i, cx| i.set_value(prof_edit.prefix.clone(), w, cx));
                            pan.clear_s3_secrets(w, cx);
                            cx.notify();
                        },
                    ))
                    .child(small(
                        cx,
                        format!("s3-del-{pid}"),
                        "删除",
                        false,
                        move |s, _, cx| {
                            s.album_dispatch(AlbumOp::DeleteS3Profile(pid_del.clone()), cx);
                        },
                    )),
            );
        }

        let mut bucket_chips = row().flex_wrap().gap_1();
        for (i, b) in a.s3_buckets.iter().enumerate() {
            let bname = b.clone();
            bucket_chips = bucket_chips.child(small(
                cx,
                format!("bkt-{i}"),
                b.clone(),
                false,
                move |s, w, cx| {
                    s.desk.album_panel.s3_fields["bucket"]
                        .update(cx, |f, cx| f.set_value(bname.clone(), w, cx));
                    cx.notify();
                },
            ));
        }

        div()
            .absolute()
            .inset_0()
            .bg(kit::scrim())
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                col()
                    .w(px(760.))
                    .max_h(px(640.))
                    .bg(rgb(kit::tokens().panel))
                    .rounded(kit::radius())
                    .border_1()
                    .border_color(rgb(kit::tokens().border))
                    .p_5()
                    .gap_3()
                    .child(
                        row()
                            .child(title("相册来源与对象存储配置"))
                            .child(div().flex_1())
                            .child(btn(cx, "src-modal-close", "关闭", false, |s, _, cx| {
                                s.desk.album_panel.show_source_modal = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        col()
                            .id("src-modal-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .gap_3()
                            .child(
                                card()
                                    .flex_none()
                                    .gap_2()
                                    .child(label("本机文件夹（支持挂载盘与移动硬盘目录）"))
                                    .child(local_list)
                                    .child(row().child(btn(cx, "src-add-local", "添加本地相册目录", true, |s, _, cx| {
                                        s.desk.album_panel.show_source_modal = false;
                                        s.pick(Pick::Directory, cx, |s, path, _, cx| {
                                            s.album_dispatch(AlbumOp::AddLocalSource(path), cx);
                                        });
                                    }))),
                            )
                            .child(
                                card()
                                    .flex_none()
                                    .gap_2()
                                    .child(label("已保存的对象存储连接（密钥使用 DPAPI 加密，只读扫描不上传修改）"))
                                    .child(saved_s3),
                            )
                            .child(
                                card()
                                    .flex_none()
                                    .gap_2()
                                    .child(label("新增 / 编辑对象存储连接 (AWS SigV4)"))
                                    .child(providers)
                                    .child(kit::input(&p.s3_fields["name"]))
                                    .child(kit::input(&p.s3_fields["endpoint"]))
                                    .child(
                                        row()
                                            .gap_2()
                                            .child(div().flex_1().child(kit::input(&p.s3_fields["region"])))
                                            .child(div().flex_1().child(kit::input(&p.s3_fields["bucket"]))),
                                    )
                                    .when(!a.s3_buckets.is_empty(), |d| d.child(bucket_chips))
                                    .child(kit::input(&p.s3_fields["prefix"]))
                                    .child(
                                        row()
                                            .gap_2()
                                            .child(div().flex_1().child(kit::input(&p.s3_fields["ak"])))
                                            .child(div().flex_1().child(kit::input(&p.s3_fields["sk"]))),
                                    )
                                    .when_some(a.s3_test_report.as_ref(), |d, (ok, msg)| {
                                        d.child(
                                            label(msg.clone())
                                                .text_color(if *ok { gpui::rgb(kit::tokens().accent) } else { rgb(kit::tokens().danger) }),
                                        )
                                    })
                                    .child(
                                        row()
                                            .flex_wrap()
                                            .gap_2()
                                            .child(small(cx, "s3-pathstyle", "Path-Style URL", p.s3_path_style, |s, _, cx| {
                                                s.desk.album_panel.s3_path_style = !s.desk.album_panel.s3_path_style;
                                                cx.notify();
                                            }))
                                            .child(btn(cx, "s3-test", "测试连接", false, |s, _, cx| {
                                                let draft = s.read_s3_draft(cx);
                                                s.album_dispatch(AlbumOp::TestS3Connection(draft), cx);
                                            }))
                                            .child(btn(cx, "s3-list-buckets", "获取存储桶列表", false, |s, _, cx| {
                                                let draft = s.read_s3_draft(cx);
                                                s.album_dispatch(AlbumOp::ListS3Buckets(draft), cx);
                                            }))
                                            .child(btn(cx, "s3-save", "保存配置", true, |s, w, cx| {
                                                let draft = s.read_s3_draft(cx);
                                                s.desk.album_panel.s3_editing_id = None;
                                                s.desk.album_panel.clear_s3_secrets(w, cx);
                                                s.album_dispatch(AlbumOp::SaveS3Profile(draft), cx);
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    fn read_s3_draft(&self, cx: &App) -> S3ProfileDraft {
        let p = &self.desk.album_panel;
        let v = |k: &str| p.s3_fields[k].read(cx).value().to_string();
        let ak = v("ak");
        let sk = v("sk");
        S3ProfileDraft {
            id: p.s3_editing_id.clone(),
            name: v("name"),
            provider: p.s3_provider,
            endpoint: v("endpoint"),
            region: v("region"),
            bucket: v("bucket"),
            prefix: v("prefix"),
            access_key: (!ak.trim().is_empty()).then_some(ak),
            secret_key: (!sk.trim().is_empty()).then_some(sk),
            path_style: p.s3_path_style,
        }
    }
}

use gpui::component::scroll::ScrollableElement as _;
