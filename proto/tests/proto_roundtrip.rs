use mtdss_proto::ctrl::*;
use mtdss_proto::manifest::*;
use mtdss_proto::signal::*;
use mtdss_proto::ws::*;
use prost::Message;

#[test]
fn ws_frame_roundtrip() {
    let f = WsClientFrame {
        frame: Some(ws_client_frame::Frame::Hello(Hello {
            device_id: "abc".into(),
            jwt: "jwt".into(),
        })),
    };
    let b = f.encode_to_vec();
    let back = WsClientFrame::decode(b.as_slice()).unwrap();
    assert!(matches!(back.frame, Some(ws_client_frame::Frame::Hello(_))));
}

#[test]
fn manifest_roundtrip() {
    let m = Manifest {
        version: mtdss_proto::MANIFEST_VERSION,
        transfer_id: "deadbeef".into(),
        files: vec![FileEntry {
            rel_path: "图😄片.jpg".into(),
            size: 3,
            sha256: vec![1; 32],
            chunks: vec![ChunkDesc { offset: 0, length: 3, sha256: vec![2; 32] }],
        }],
        sender_signature: vec![9; 64],
    };
    let b = m.encode_to_vec();
    let back = Manifest::decode(b.as_slice()).unwrap();
    assert_eq!(back.files[0].rel_path, "图😄片.jpg");
}

#[test]
fn envelope_roundtrip() {
    let e = SignalEnvelope { sender_device_id: "d1".into(), sealed: vec![7, 7] };
    let b = e.encode_to_vec();
    let back = SignalEnvelope::decode(b.as_slice()).unwrap();
    assert_eq!(back.sealed, vec![7, 7]);
}

#[test]
fn ws_client_relay_release_roundtrip() {
    // v3p6 Task 7 显式释放面:RelayRelease{sid} 编解码往返,sid 保真
    let f = WsClientFrame {
        frame: Some(ws_client_frame::Frame::RelayRelease(RelayRelease { sid: 42 })),
    };
    let b = f.encode_to_vec();
    let back = WsClientFrame::decode(b.as_slice()).unwrap();
    match back.frame {
        Some(ws_client_frame::Frame::RelayRelease(rr)) => assert_eq!(rr.sid, 42),
        other => panic!("expected relay_release, got {other:?}"),
    }
}

// ---------- V4-1 预览波 Task 1:三组新消息的 golden 往返样例 ----------
//
// 契约期望:新消息一律经 CtrlRequest/CtrlResponse oneof 包裹往返(消息
// 包消息纪律);mtime 缺省形(0 = 不可得)必须与满形同等可解——旧端解新
// op 得 body=None、新端解缺省形得 0,互通不破。

/// 按需读:FileReadRangeRequest 满形逐字段保真 + mtime 缺省形(0)可解。
#[test]
fn ctrl_preview_read_range_roundtrip() {
    let req = CtrlRequest {
        version: mtdss_proto::CTRL_VERSION,
        body: Some(ctrl_request::Body::FileReadRange(FileReadRangeRequest {
            device_id: "dev-peer-fixed".into(),
            path: "/远端/契约 视频.mp4".into(),
            mtime: 1_760_000_000_000,
            size: 4096,
            offset: 1024,
            len: 512,
        })),
    };
    let back = CtrlRequest::decode(req.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_request::Body::FileReadRange(r)) => {
            assert_eq!(r.device_id, "dev-peer-fixed");
            assert_eq!(r.path, "/远端/契约 视频.mp4");
            assert_eq!(r.mtime, 1_760_000_000_000);
            assert_eq!(r.size, 4096);
            assert_eq!(r.offset, 1024);
            assert_eq!(r.len, 512);
        }
        other => panic!("expected file_read_range, got {other:?}"),
    }
    // mtime 缺省形:桥条目无 mtime → 缺省 0(handle 以 (path,size) 退化键)
    let req = CtrlRequest {
        version: mtdss_proto::CTRL_VERSION,
        body: Some(ctrl_request::Body::FileReadRange(FileReadRangeRequest {
            device_id: "dev-peer-fixed".into(),
            path: "/远端/无 mtime.bin".into(),
            mtime: 0,
            size: 8,
            offset: 0,
            len: 8,
        })),
    };
    let back = CtrlRequest::decode(req.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_request::Body::FileReadRange(r)) => {
            assert_eq!(r.mtime, 0, "缺省形必须可解且 mtime=0");
            assert_eq!(r.size, 8);
        }
        other => panic!("expected file_read_range, got {other:?}"),
    }
}

/// 缩略图:ThumbRequest(width 面)/ThumbResponse(jpeg 字节保真)经包裹
/// 往返;响应空字节 = 无缩略图(发起端回退类型图标)。
#[test]
fn ctrl_preview_thumb_roundtrip() {
    let req = CtrlRequest {
        version: mtdss_proto::CTRL_VERSION,
        body: Some(ctrl_request::Body::Thumb(ThumbRequest {
            path: "/远端/契约 图样.jpg".into(),
            mtime: 0, // 缺省形同往
            size: 4096,
            width: 256,
        })),
    };
    let back = CtrlRequest::decode(req.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_request::Body::Thumb(r)) => {
            assert_eq!(r.path, "/远端/契约 图样.jpg");
            assert_eq!(r.mtime, 0);
            assert_eq!(r.size, 4096);
            assert_eq!(r.width, 256);
        }
        other => panic!("expected thumb, got {other:?}"),
    }
    let resp = CtrlResponse {
        version: mtdss_proto::CTRL_VERSION,
        ok: true,
        body: Some(ctrl_response::Body::Thumb(ThumbResponse {
            jpeg: vec![0xFF, 0xD8, 0xFF, 0xE0],
        })),
    };
    let back = CtrlResponse::decode(resp.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_response::Body::Thumb(r)) => {
            assert_eq!(r.jpeg, vec![0xFF, 0xD8, 0xFF, 0xE0]);
            assert!(back.ok);
        }
        other => panic!("expected thumb response, got {other:?}"),
    }
    // 空字节形(失败回退面):解码出空 jpeg,ok 恒 true
    let resp = CtrlResponse {
        version: mtdss_proto::CTRL_VERSION,
        ok: true,
        body: Some(ctrl_response::Body::Thumb(ThumbResponse { jpeg: vec![] })),
    };
    let back = CtrlResponse::decode(resp.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_response::Body::Thumb(r)) => assert!(r.jpeg.is_empty()),
        other => panic!("expected thumb response, got {other:?}"),
    }
}

/// 转码会话:open 请求(target=HLS)/open 响应(session_id/segment_ms/mime)
/// /segment 请求/cancel 经包裹往返,session_id 保真。
#[test]
fn ctrl_preview_rendition_roundtrip() {
    // start_at_ms 显式形(V4-1 T15b:远跳重开,起点毫秒 = 目标段索引×段长)
    let req = CtrlRequest {
        version: mtdss_proto::CTRL_VERSION,
        body: Some(ctrl_request::Body::RenditionOpen(RenditionOpenRequest {
            path: "/远端/契约 影片.mov".into(),
            mtime: 1_760_000_000_000,
            size: 1 << 20,
            target: RenditionTarget::Hls as i32,
            start_at_ms: 48_000,
        })),
    };
    let back = CtrlRequest::decode(req.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_request::Body::RenditionOpen(r)) => {
            assert_eq!(r.path, "/远端/契约 影片.mov");
            assert_eq!(r.mtime, 1_760_000_000_000);
            assert_eq!(r.size, 1 << 20);
            assert_eq!(r.target(), RenditionTarget::Hls);
            assert_eq!(r.start_at_ms, 48_000, "起点毫秒显式形保真");
        }
        other => panic!("expected rendition_open, got {other:?}"),
    }
    // start_at_ms 缺省形(0 = 从头):旧端/旧客户端不填即此形,必须同等
    // 可解(互通不破的钉面)
    let req = CtrlRequest {
        version: mtdss_proto::CTRL_VERSION,
        body: Some(ctrl_request::Body::RenditionOpen(RenditionOpenRequest {
            path: "/远端/契约 影片.mov".into(),
            mtime: 1_760_000_000_000,
            size: 1 << 20,
            target: RenditionTarget::Hls as i32,
            start_at_ms: 0,
        })),
    };
    let back = CtrlRequest::decode(req.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_request::Body::RenditionOpen(r)) => {
            assert_eq!(r.start_at_ms, 0, "缺省形必须可解且 start_at_ms=0");
            assert_eq!(r.target(), RenditionTarget::Hls);
        }
        other => panic!("expected rendition_open, got {other:?}"),
    }
    let resp = CtrlResponse {
        version: mtdss_proto::CTRL_VERSION,
        ok: true,
        body: Some(ctrl_response::Body::RenditionOpen(RenditionOpenResponse {
            session_id: 0xDEAD_BEEF,
            segment_ms: 4000,
            mime: "video/iso.segment".into(),
            duration_ms: 26_000, // r29:源总时长面(0 = 未知 EVENT 形)
        })),
    };
    let back = CtrlResponse::decode(resp.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_response::Body::RenditionOpen(r)) => {
            assert_eq!(r.session_id, 0xDEAD_BEEF);
            assert_eq!(r.segment_ms, 4000);
            assert_eq!(r.mime, "video/iso.segment");
        }
        other => panic!("expected rendition_open response, got {other:?}"),
    }
    // 拉段(响应=流式 chunk 帧,帧序在 T2,此处只锁请求形状)+ 取消
    for body in [
        ctrl_request::Body::RenditionSegment(RenditionSegmentRequest {
            session_id: 0xDEAD_BEEF,
            index: 7,
        }),
        ctrl_request::Body::RenditionCancel(RenditionCancel {
            session_id: 0xDEAD_BEEF,
        }),
    ] {
        let req = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(body),
        };
        let back = CtrlRequest::decode(req.encode_to_vec().as_slice()).unwrap();
        match back.body {
            Some(ctrl_request::Body::RenditionSegment(r)) => {
                assert_eq!(r.session_id, 0xDEAD_BEEF);
                assert_eq!(r.index, 7);
            }
            Some(ctrl_request::Body::RenditionCancel(r)) => {
                assert_eq!(r.session_id, 0xDEAD_BEEF);
            }
            other => panic!("expected rendition segment/cancel, got {other:?}"),
        }
    }
}

/// DirEntry.duration_secs(V4-1 T21 增量,只增不改号):满形逐字段保真 +
/// 缺省形(0 = 未知)可解——源端便宜处可得才填(照片库在册元数据),桌面
/// 扫描恒 0;旧端解新字段成缺省 0,互通不破(ListResponse 包裹往返)。
#[test]
fn ctrl_dir_entry_duration_secs_roundtrip() {
    // 满形:视频条目携时长(秒;double 小数保真)
    let resp = CtrlResponse {
        version: mtdss_proto::CTRL_VERSION,
        ok: true,
        body: Some(ctrl_response::Body::List(ListResponse {
            entries: vec![DirEntry {
                name: "契约 视频.mp4".into(),
                path: "/远端/契约 视频.mp4".into(),
                size: 1 << 20,
                mtime_ms: 1_760_000_000_000,
                atime_ms: 0,
                ctime_ms: 0,
                is_dir: false,
                children: None,
                duration_secs: 91.5,
                width: 4032,
                height: 3024,
            }],
            truncated: false,
        })),
    };
    let back = CtrlResponse::decode(resp.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_response::Body::List(r)) => {
            assert_eq!(r.entries.len(), 1);
            let e = &r.entries[0];
            assert_eq!(e.name, "契约 视频.mp4");
            assert!((e.duration_secs - 91.5).abs() < f64::EPSILON, "时长满形保真");
        }
        other => panic!("expected list response, got {other:?}"),
    }
    // 缺省形:目录项/未知时长条目 duration_secs=0 同等可解(旧端不填即此形)
    let resp = CtrlResponse {
        version: mtdss_proto::CTRL_VERSION,
        ok: true,
        body: Some(ctrl_response::Body::List(ListResponse {
            entries: vec![DirEntry {
                name: "文档 目录".into(),
                path: "/远端/文档 目录".into(),
                size: 0,
                mtime_ms: 1_760_000_000_000,
                atime_ms: 0,
                ctime_ms: 0,
                is_dir: true,
                children: Some(DirChildren { count: 2 }),
                duration_secs: 0.0,
                width: 0,
                height: 0,
            }],
            truncated: false,
        })),
    };
    let back = CtrlResponse::decode(resp.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_response::Body::List(r)) => {
            let e = &r.entries[0];
            assert_eq!(e.duration_secs, 0.0, "缺省形必须可解且 duration_secs=0");
            assert_eq!(e.children.as_ref().map(|c| c.count), Some(2));        }
        other => panic!("expected list response, got {other:?}"),
    }
}

// ---------- V4-1 预览波 Task 2:流式响应帧序的 golden 往返样例 ----------
/// 流式帧序:DataBegin/DataChunk/DataEnd 经 CtrlResponse 包裹往返,
/// stream_id 与 chunk 字节逐字节保真(响应端泵与发起端读循环的共同契约)。
#[test]
fn ctrl_stream_data_frames_roundtrip() {
    // 首帧:DataBegin{stream_id}
    let resp = CtrlResponse {
        version: mtdss_proto::CTRL_VERSION,
        ok: true,
        body: Some(ctrl_response::Body::DataBegin(DataBegin { stream_id: 7 })),
    };
    let back = CtrlResponse::decode(resp.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_response::Body::DataBegin(b)) => assert_eq!(b.stream_id, 7),
        other => panic!("expected data_begin, got {other:?}"),
    }
    // 若干 DataChunk{stream_id,bytes}(含空块形:零长读段)
    for data in [vec![1u8, 2, 3], Vec::new()] {
        let resp = CtrlResponse {
            version: mtdss_proto::CTRL_VERSION,
            ok: true,
            body: Some(ctrl_response::Body::DataChunk(DataChunk {
                stream_id: 7,
                data: data.clone(),
            })),
        };
        let back = CtrlResponse::decode(resp.encode_to_vec().as_slice()).unwrap();
        match back.body {
            Some(ctrl_response::Body::DataChunk(c)) => {
                assert_eq!(c.stream_id, 7);
                assert_eq!(c.data, data);
            }
            other => panic!("expected data_chunk, got {other:?}"),
        }
    }
    // 末帧:DataEnd{stream_id}
    let resp = CtrlResponse {
        version: mtdss_proto::CTRL_VERSION,
        ok: true,
        body: Some(ctrl_response::Body::DataEnd(DataEnd { stream_id: 7 })),
    };
    let back = CtrlResponse::decode(resp.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_response::Body::DataEnd(e)) => assert_eq!(e.stream_id, 7),
        other => panic!("expected data_end, got {other:?}"),
    }
}

// ---------- V4-2 超级剪切板波 Task 1:剪切板消息组的 golden 往返样例 ----------
//
// 契约期望:新变体一律经 CtrlRequest/CtrlResponse oneof 包裹往返(编号
// 19/20/21 只增不改号);push 单帧携文字条目+文件条目+墓碑,字段逐位保真;
// digest 握手概要指纹(count/fold/max_last_copied_ms)逐字段保真。

/// 剪切板三变体:digest 握手(空体+概要指纹)、push 增量(文字条目+文件
/// 条目+墓碑逐字段相等)、fetch(空体)+ClipboardBatch 往返。编号 19/20/21
/// (req)与 19/21(resp)的映射由 proto 源钉死,本往返钉消息形状(fetch
/// 响应复用流式帧 14/17/18,无独立号)。
#[test]
fn clipboard_roundtrip() {
    // digest 握手:空体请求 → 概要指纹响应
    let req = CtrlRequest {
        version: mtdss_proto::CTRL_VERSION,
        body: Some(ctrl_request::Body::ClipboardDigest(ClipboardDigest {})),
    };
    let back = CtrlRequest::decode(req.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_request::Body::ClipboardDigest(_)) => {}
        other => panic!("expected clipboard_digest, got {other:?}"),
    }
    let resp = CtrlResponse {
        version: mtdss_proto::CTRL_VERSION,
        ok: true,
        body: Some(ctrl_response::Body::ClipboardDigestResp(ClipboardDigestResp {
            count: 2,
            fold: 0xDEAD_BEEF_CAFE,
            max_last_copied_ms: 1_760_000_000_000,
        })),
    };
    let back = CtrlResponse::decode(resp.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_response::Body::ClipboardDigestResp(r)) => {
            assert_eq!(r.count, 2, "条目数保真");
            assert_eq!(r.fold, 0xDEAD_BEEF_CAFE, "折叠指纹保真");
            assert_eq!(r.max_last_copied_ms, 1_760_000_000_000, "最新复制时刻保真");
        }
        other => panic!("expected clipboard_digest_resp, got {other:?}"),
    }
    // fetch 全量:空体请求(变体 20)→ 响应侧复用流式帧序(无独立号),
    // 批载体 ClipboardBatch{entries, tombstones} 本体往返保真
    let req = CtrlRequest {
        version: mtdss_proto::CTRL_VERSION,
        body: Some(ctrl_request::Body::ClipboardFetch(ClipboardFetch {})),
    };
    let back = CtrlRequest::decode(req.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_request::Body::ClipboardFetch(_)) => {}
        other => panic!("expected clipboard_fetch, got {other:?}"),
    }
    let batch = ClipboardBatch {
        entries: vec![ClipboardEntry {
            id: "d".repeat(64),
            is_files: false,
            text: "契约 全量".into(),
            chars: 5,
            files: vec![],
            thumbs: vec![],
            total_size: 13, // UTF-8 字节面(4 中文×3 + 1 空格;T8 评审携带订正)
            origin_device: "dev-a".into(),
            last_device: "dev-a".into(),
            last_copied_ms: 1_760_000_300_000,
            origin_ms: 1_760_000_300_000,
            truncated_total: 0, // 未截断(V4-2 T8:缺省形 0 = None)
            is_image: false,
            image_dib: Vec::new(),
        }],
        tombstones: vec![ClipboardTombstone {
            id: "e".repeat(64),
            deleted_ms: 1_760_000_400_000,
            deleted_by: "dev-b".into(),
        }],
    };
    let back = ClipboardBatch::decode(batch.encode_to_vec().as_slice()).unwrap();
    assert_eq!(back.entries.len(), 1);
    assert_eq!(back.entries[0].id, "d".repeat(64));
    assert_eq!(back.entries[0].text, "契约 全量");
    assert_eq!(back.tombstones.len(), 1);
    assert_eq!(back.tombstones[0].id, "e".repeat(64));
    assert_eq!(back.tombstones[0].deleted_by, "dev-b");
    // push 增量:文字条目 + 文件条目 + 墓碑(单帧小消息)
    let push = ClipboardPush {
        entries: vec![
            ClipboardEntry {
                id: "a".repeat(64),
                is_files: false,
                text: "契约 剪切板 文字".into(),
                chars: 9,
                files: vec![],
                thumbs: vec![],
                total_size: 23, // UTF-8 字节面(7 中文×3 + 2 空格)
                origin_device: "dev-a".into(),
                last_device: "dev-b".into(), // 置顶翻 last_device,origin 不动
                last_copied_ms: 1_760_000_000_000,
                origin_ms: 1_759_999_000_000,
                truncated_total: 0,
                is_image: false,
                image_dib: Vec::new(),
            },
            ClipboardEntry {
                id: "b".repeat(64),
                is_files: true,
                text: String::new(), // 文件条目无文字
                chars: 0,
                files: vec![
                    ClipboardFile {
                        path: "/远端/契约 文件.txt".into(),
                        name: "契约 文件.txt".into(),
                        size: 4096,
                        mtime: 1_760_000_000_000,
                    },
                    ClipboardFile {
                        path: "/远端/无 mtime.bin".into(),
                        name: "无 mtime.bin".into(),
                        size: 8,
                        mtime: 0, // 缺省形:桥条目无 mtime
                    },
                ],
                thumbs: vec![
                    b"\xff\xd8fake-jpeg-0".to_vec(), // 线上=真实 JPEG 字节
                    b"\xff\xd8fake-jpeg-1".to_vec(),
                ],
                total_size: 4104,
                origin_device: "dev-a".into(),
                last_device: "dev-a".into(),
                last_copied_ms: 1_760_000_100_000,
                origin_ms: 1_760_000_100_000,
                truncated_total: 65, // 截断可见面(V4-2 T8:65 文件 → 64+总数)
                is_image: false,
                image_dib: Vec::new(),
            },
        ],
        tombstones: vec![ClipboardTombstone {
            id: "c".repeat(64),
            deleted_ms: 1_760_000_200_000,
            deleted_by: "dev-a".into(),
        }],
    };
    let req = CtrlRequest {
        version: mtdss_proto::CTRL_VERSION,
        body: Some(ctrl_request::Body::ClipboardPush(push.clone())),
    };
    let back = CtrlRequest::decode(req.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_request::Body::ClipboardPush(p)) => {
            assert_eq!(p.entries.len(), 2);
            let t = &p.entries[0]; // 文字条目逐字段相等
            assert_eq!(t.id, "a".repeat(64));
            assert!(!t.is_files);
            assert_eq!(t.text, "契约 剪切板 文字");
            assert_eq!(t.chars, 9);
            assert!(t.files.is_empty());
            assert!(t.thumbs.is_empty());
            assert_eq!(t.total_size, 23);
            assert_eq!(t.origin_device, "dev-a");
            assert_eq!(t.last_device, "dev-b");
            assert_eq!(t.last_copied_ms, 1_760_000_000_000);
            assert_eq!(t.origin_ms, 1_759_999_000_000);
            assert_eq!(t.truncated_total, 0, "未截断 = 缺省 0");
            let f = &p.entries[1]; // 文件条目逐字段相等
            assert_eq!(f.id, "b".repeat(64));
            assert!(f.is_files);
            assert!(f.text.is_empty());
            assert_eq!(f.chars, 0);
            assert_eq!(f.files.len(), 2);
            assert_eq!(f.files[0].path, "/远端/契约 文件.txt");
            assert_eq!(f.files[0].name, "契约 文件.txt");
            assert_eq!(f.files[0].size, 4096);
            assert_eq!(f.files[0].mtime, 1_760_000_000_000);
            assert_eq!(f.files[1].mtime, 0, "mtime 缺省形必须可解且 =0");
            assert_eq!(
                f.thumbs,
                vec![
                    b"\xff\xd8fake-jpeg-0".to_vec(),
                    b"\xff\xd8fake-jpeg-1".to_vec()
                ],
                "缩略图=真实 JPEG 字节逐张保真"
            );
            assert_eq!(f.total_size, 4104);
            assert_eq!(f.origin_device, "dev-a");
            assert_eq!(f.last_device, "dev-a");
            assert_eq!(f.last_copied_ms, 1_760_000_100_000);
            assert_eq!(f.origin_ms, 1_760_000_100_000);
            assert_eq!(f.truncated_total, 65, "截断可见面逐字节保真");
            assert_eq!(p.tombstones.len(), 1);
            let tb = &p.tombstones[0];
            assert_eq!(tb.id, "c".repeat(64));
            assert_eq!(tb.deleted_ms, 1_760_000_200_000);
            assert_eq!(tb.deleted_by, "dev-a");
        }
        other => panic!("expected clipboard_push, got {other:?}"),
    }
    // push 回执:applied 应用条数
    let resp = CtrlResponse {
        version: mtdss_proto::CTRL_VERSION,
        ok: true,
        body: Some(ctrl_response::Body::ClipboardPushResp(ClipboardPushResp {
            applied: 1,
        })),
    };
    let back = CtrlResponse::decode(resp.encode_to_vec().as_slice()).unwrap();
    match back.body {
        Some(ctrl_response::Body::ClipboardPushResp(r)) => assert_eq!(r.applied, 1),
        other => panic!("expected clipboard_push_resp, got {other:?}"),
    }
}
