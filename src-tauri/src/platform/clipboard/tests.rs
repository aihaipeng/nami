use super::*;

#[test]
fn native_image_representations_preserve_bytes_and_explicit_priority() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.native-images.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let png = include_bytes!("../../../icons/icon.png");
        let data = objc2_foundation::NSData::with_bytes(png);
        let bitmap: Retained<AnyObject> =
            msg_send![class!(NSBitmapImageRep), imageRepWithData: &*data];
        let properties: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
        let encode = |format: usize| {
            let data: Retained<objc2_foundation::NSData> =
                msg_send![&*bitmap, representationUsingType: format, properties: &*properties];
            data.to_vec()
        };
        let tiff = encode(0);
        let gif = encode(2);
        let jpeg = encode(3);
        let webp = [
            0x52, 0x49, 0x46, 0x46, 0x44, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50,
            0x38, 0x58, 0x0a, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01,
            0x00, 0x00, 0x41, 0x4c, 0x50, 0x48, 0x05, 0x00, 0x00, 0x00, 0x00, 0x0b, 0x04, 0x10,
            0x11, 0x00, 0x56, 0x50, 0x38, 0x20, 0x18, 0x00, 0x00, 0x00, 0x30, 0x01, 0x00, 0x9d,
            0x01, 0x2a, 0x02, 0x00, 0x02, 0x00, 0x02, 0x00, 0x34, 0x25, 0xa4, 0x00, 0x03, 0x70,
            0x00, 0xfe, 0xfb, 0x94, 0x00, 0x00,
        ];
        let formats: [(&str, &[u8], &str); 5] = [
            ("public.png", png, "png"),
            ("public.tiff", &tiff, "tiff"),
            ("org.webmproject.webp", &webp, "webp"),
            ("com.compuserve.gif", &gif, "gif"),
            ("public.jpeg", &jpeg, "jpg"),
        ];
        let capture = |representations: &[(&str, &[u8], &str)]| {
            let _: isize = msg_send![board, clearContents];
            let items: Retained<AnyObject> =
                msg_send![class!(NSMutableArray), arrayWithCapacity: representations.len()];
            for &(kind, bytes, _) in representations {
                let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
                set_bytes(&item, kind, bytes).unwrap();
                let _: () = msg_send![&*items, addObject: &*item];
            }
            let written: bool = msg_send![board, writeObjects: &*items];
            assert!(written);
            read(board).map(|capture| capture.map(|(_, payload)| payload))
        };
        let results = [
            capture(&formats[2..3]),
            capture(&formats[3..4]),
            capture(&formats[4..]),
            capture(&[formats[4], formats[1]]),
            capture(&[formats[1], formats[0]]),
            capture(&[("public.png", &png[..8], "png"), formats[2]]),
            capture(&[
                ("public.jpeg", &jpeg[..jpeg.len() / 2], "jpg"),
                ("public.utf8-plain-text", b"fallback", ""),
            ]),
        ];
        let _: () = msg_send![board, releaseGlobally];
        for (result, &(_, bytes, extension)) in results[..6].iter().zip([
            &formats[2],
            &formats[3],
            &formats[4],
            &formats[1],
            &formats[0],
            &formats[2],
        ]) {
            assert!(
                matches!(result, Ok(Some(ClipboardPayload::Image { bytes: actual, extension: ext })) if actual == bytes && ext == extension),
                "expected {extension}, got {:?}",
                result.as_ref().map(|payload| match payload {
                    Some(ClipboardPayload::Image { bytes, extension }) =>
                        Some((bytes.len(), extension)),
                    _ => None,
                })
            );
        }
        assert_eq!(
            results[6],
            Ok(Some(ClipboardPayload::Text("fallback".into())))
        );
    }
}

#[test]
fn native_file_batches_preserve_paths_and_reject_privacy_and_count_violations() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.native-files.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let publish = |count: usize, extra: Option<(&str, &str)>| {
            let _: isize = msg_send![board, clearContents];
            let items: Retained<AnyObject> =
                msg_send![class!(NSMutableArray), arrayWithCapacity: count + 1];
            let mut expected = Vec::with_capacity(count);
            for index in 0..count {
                let path = match index {
                    0..=1 => "/nami-synthetic/local.txt".into(),
                    2 => "/nami-synthetic/空 格#%.txt".into(),
                    _ => format!("/nami-synthetic/{index}.txt"),
                };
                let ns_path = NSString::from_str(&path);
                let url: Retained<AnyObject> = msg_send![class!(NSURL), fileURLWithPath: &*ns_path];
                let value: Retained<NSString> = msg_send![&*url, absoluteString];
                let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
                set_bytes(&item, "public.file-url", value.to_string().as_bytes()).unwrap();
                let _: () = msg_send![&*items, addObject: &*item];
                expected.push(path);
            }
            if let Some((kind, value)) = extra {
                let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
                set_bytes(&item, kind, value.as_bytes()).unwrap();
                let _: () = msg_send![&*items, addObject: &*item];
            }
            let written: bool = msg_send![board, writeObjects: &*items];
            assert!(written);
            expected
        };
        for count in [1000, MAX_FILE_COUNT] {
            let expected = publish(count, None);
            let types: Retained<NSArray<NSString>> = msg_send![board, types];
            assert_eq!(pasteboard_source_bundle(board, &types), None);
            assert_eq!(
                read(board).map(|capture| capture.map(|(_, payload)| payload)),
                Ok(Some(ClipboardPayload::Files(expected)))
            );
        }
        let start_batch = || {
            let mut remaining = RemainingFiles::default();
            let (version, payload) = read_version_step(
                board,
                version(board),
                &|_| false,
                CaptureSizeLimits::unbounded_strict(),
                false,
                None,
                Some(&mut remaining),
            )
            .unwrap()
            .unwrap();
            assert!(remaining.pending());
            assert!(
                matches!(&payload, ClipboardPayload::Files(paths) if paths.len() == FILES_PER_TURN)
            );
            (
                ClipboardCapture {
                    version,
                    payload,
                    source_app: None,
                },
                remaining,
            )
        };
        let expected = publish(2 * FILES_PER_TURN + 1, None);
        let (mut capture, mut remaining) = start_batch();
        assert!(!remaining.advance(board, &mut capture, &|_| false).unwrap());
        assert!(remaining.advance(board, &mut capture, &|_| false).unwrap());
        assert_eq!(capture.payload, ClipboardPayload::Files(expected));
        let (mut capture, mut remaining) = start_batch();
        publish(1, None);
        assert_eq!(
            remaining.advance(board, &mut capture, &|_| false),
            Err("clipboard_changed")
        );
        let expected = publish(
            3,
            Some(("public.file-url", "https://example.invalid/not-a-file")),
        );
        assert_eq!(
            read(board).map(|capture| capture.map(|(_, payload)| payload)),
            Ok(Some(ClipboardPayload::Files(expected)))
        );
        publish(3, Some(("example.synthetic.ignored", "hidden")));
        assert_eq!(
            read_version(
                board,
                version(board),
                &|kind| kind == "example.synthetic.ignored",
                CaptureSizeLimits::unbounded_strict()
            ),
            Ok(None)
        );
        publish(
            MAX_FILE_COUNT,
            Some(("public.utf8-plain-text", "over item limit")),
        );
        assert_eq!(read(board), Err("clipboard_capture_limit"));
        let _: () = msg_send![board, releaseGlobally];
    }
}

#[test]
fn file_urls_take_precedence_over_auxiliary_pasteboard_images_during_capture() {
    unsafe {
        let name = NSString::from_str(&format!("dev.local.nami.mixed.{}", uuid::Uuid::new_v4()));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let paths = vec![std::env::temp_dir()
            .to_string_lossy()
            .trim_end_matches('/')
            .to_owned()];
        write(board, &ClipboardPayload::Files(paths.clone())).unwrap();
        let image = include_bytes!("../../../icons/icon.png");
        let data: Retained<AnyObject> =
            msg_send![class!(NSData), dataWithBytes: image.as_ptr(), length: image.len()];
        let _: bool = msg_send![board, setData: &*data, forType: ns_string!("public.png")];
        let captured = read(board).unwrap().unwrap().1;
        let _: () = msg_send![board, releaseGlobally];
        assert_eq!(captured, ClipboardPayload::Files(paths));
    }
}

#[test]
fn legacy_mixed_write_still_publishes_files_and_only_image_fallback_survives_missing_files() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.mixed-copy.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let root = std::env::temp_dir().join(format!("nami-mixed-copy-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let first = root.join("first #一.png");
        let second = root.join("second %二.txt");
        let image = include_bytes!("../../../icons/icon.png").to_vec();
        std::fs::write(&first, &image).unwrap();
        std::fs::write(&second, b"synthetic").unwrap();
        let paths = vec![
            first.to_string_lossy().into_owned(),
            second.to_string_lossy().into_owned(),
        ];
        let mixed = ClipboardPayload::FilesImage {
            paths: paths.clone(),
            bytes: image.clone(),
            extension: "png".into(),
            image_fallback: false,
        };
        write(board, &mixed).unwrap();
        assert_eq!(
            read(board).unwrap().unwrap().1,
            ClipboardPayload::Files(paths.clone())
        );
        let items: Retained<AnyObject> = msg_send![board, pasteboardItems];
        let count: usize = msg_send![&*items, count];
        assert_eq!(count, 2);
        for kind in PRIVATE_TYPES {
            write(board, &mixed).unwrap();
            let kind = NSString::from_str(kind);
            let _: bool = msg_send![board, setString: ns_string!(""), forType: &*kind];
            assert!(read(board).unwrap().is_none());
        }
        write(board, &mixed).unwrap();
        std::fs::remove_file(&second).unwrap();
        let previous = read(board).unwrap();
        assert_eq!(write(board, &mixed), Err(("clipboard_file_missing", None)));
        assert_eq!(read(board).unwrap(), previous);
        std::fs::remove_file(&first).unwrap();
        let fallback = ClipboardPayload::FilesImage {
            paths: vec![paths[0].clone()],
            bytes: image.clone(),
            extension: "png".into(),
            image_fallback: true,
        };
        write(board, &fallback).unwrap();
        assert_eq!(
            read(board).unwrap().unwrap().1,
            ClipboardPayload::Image {
                bytes: image,
                extension: "png".into()
            }
        );
        let _: () = msg_send![board, releaseGlobally];
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn image_history_publishes_png_and_leaves_out_the_snapshot_file() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.image-png.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let png = include_bytes!("../../../icons/icon.png").to_vec();
        let file_url = |board: *mut AnyObject| -> Option<String> {
            let value: Option<Retained<NSString>> =
                msg_send![board, stringForType: ns_string!("public.file-url")];
            value
                .map(|value| value.to_string())
                .filter(|value| !value.is_empty())
        };
        write(
            board,
            &ClipboardPayload::Image {
                bytes: png.clone(),
                extension: "png".into(),
            },
        )
        .unwrap();
        assert_eq!(
            read(board).unwrap().unwrap().1,
            ClipboardPayload::Image {
                bytes: png.clone(),
                extension: "png".into()
            }
        );
        assert_eq!(file_url(board), None);
        let source: Retained<AnyObject> =
            msg_send![class!(NSData), dataWithBytes: png.as_ptr(), length: png.len()];
        let bitmap: Option<Retained<AnyObject>> =
            msg_send![class!(NSBitmapImageRep), imageRepWithData: &*source];
        let bitmap = bitmap.expect("png fixture must decode");
        let tiff: Option<Retained<AnyObject>> = msg_send![&*bitmap, TIFFRepresentation];
        let tiff = tiff.expect("png fixture must encode to tiff");
        let length: usize = msg_send![&*tiff, length];
        let pointer: *const u8 = msg_send![&*tiff, bytes];
        let tiff = std::slice::from_raw_parts(pointer, length).to_vec();
        let prepared = prepare_image_paste(ClipboardPayload::Image {
            bytes: tiff,
            extension: "tiff".into(),
        });
        let ClipboardPayload::Image {
            bytes: converted,
            extension,
        } = &prepared
        else {
            panic!("tiff image must stay an image");
        };
        assert_eq!(extension, "png");
        assert!(converted.starts_with(b"\x89PNG\r\n\x1a\n"));
        write(board, &prepared).unwrap();
        match read(board).unwrap().unwrap().1 {
            ClipboardPayload::Image { bytes, extension } => {
                assert_eq!(extension, "png");
                assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
            }
            other => panic!("tiff write must be read back as png, got {other:?}"),
        }
        assert_eq!(file_url(board), None);
        let root = std::env::temp_dir().join(format!("nami-image-png-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let snapshot = root.join("snapshot.png");
        std::fs::write(&snapshot, &png).unwrap();
        write(
            board,
            &ClipboardPayload::FilesImage {
                paths: vec![snapshot.to_string_lossy().into_owned()],
                bytes: png.clone(),
                extension: "png".into(),
                image_fallback: true,
            },
        )
        .unwrap();
        assert_eq!(
            read(board).unwrap().unwrap().1,
            ClipboardPayload::Image {
                bytes: png,
                extension: "png".into()
            }
        );
        assert_eq!(file_url(board), None);
        let jpeg = include_bytes!("../../../../tests/fixtures/clipboard-wide.jpg").to_vec();
        let prepared_jpeg = prepare_image_paste(ClipboardPayload::Image {
            bytes: jpeg.clone(),
            extension: "jpg".into(),
        });
        let ClipboardPayload::Image {
            bytes: jpeg_png,
            extension: jpeg_ext,
        } = &prepared_jpeg
        else {
            panic!("jpeg image must stay an image");
        };
        assert_eq!(jpeg_ext, "png");
        assert!(jpeg_png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(
            crate::platform::image_dimensions(jpeg_png).unwrap(),
            crate::platform::image_dimensions(&jpeg).unwrap()
        );
        write(board, &prepared_jpeg).unwrap();
        match read(board).unwrap().unwrap().1 {
            ClipboardPayload::Image { bytes, extension } => {
                assert_eq!(extension, "png");
                assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
            }
            other => panic!("jpeg write must be read back as png, got {other:?}"),
        }
        assert_eq!(file_url(board), None);
        let _: () = msg_send![board, releaseGlobally];
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn an_oversized_optional_file_icon_does_not_discard_the_files() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.icon-limit.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let paths = vec![std::env::temp_dir()
            .to_string_lossy()
            .trim_end_matches('/')
            .to_owned()];
        write(board, &ClipboardPayload::Files(paths.clone())).unwrap();
        let data: Retained<AnyObject> = msg_send![class!(NSMutableData), dataWithLength: LIMIT + 1];
        let _: bool = msg_send![board, setData: &*data, forType: ns_string!("public.png")];
        assert_eq!(
            read(board).unwrap().unwrap().1,
            ClipboardPayload::Files(paths)
        );
        let _: isize = msg_send![board, clearContents];
        let _: bool = msg_send![board, setData: &*data, forType: ns_string!("public.png")];
        assert_eq!(read(board), Err("clipboard_capture_limit"));
        let _: () = msg_send![board, releaseGlobally];
    }
}

#[test]
fn synthetic_clipboard_roundtrips_and_protects_private_and_missing_files() {
    super::test_clipboard_history().unwrap();
}

#[test]
fn custom_ignored_pasteboard_types_skip_capture_without_weakening_builtin_private_types() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.custom-uti.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let _: isize = msg_send![board, clearContents];
        let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![&*item, setString: ns_string!("secret payload"), forType: ns_string!("public.utf8-plain-text")];
        let _: bool = msg_send![&*item, setString: ns_string!("1"), forType: ns_string!("com.example.custom-secret")];
        let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
        let _: bool = msg_send![board, writeObjects: &*items];
        let initial = version(board);
        assert!(read_version(
            board,
            initial,
            &|kind| kind == "com.example.custom-secret",
            CaptureSizeLimits::unbounded_strict(),
        )
        .unwrap()
        .is_none());
        assert_eq!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict()
            )
            .unwrap()
            .unwrap()
            .1,
            ClipboardPayload::Text("secret payload".into())
        );
        let _: isize = msg_send![board, clearContents];
        let concealed: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![&*concealed, setString: ns_string!("pw"), forType: ns_string!("public.utf8-plain-text")];
        let _: bool = msg_send![&*concealed, setString: ns_string!(""), forType: ns_string!("org.nspasteboard.ConcealedType")];
        let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*concealed];
        let _: bool = msg_send![board, writeObjects: &*items];
        let initial = version(board);
        assert!(read_version(
            board,
            initial,
            &|_| false,
            CaptureSizeLimits::unbounded_strict(),
        )
        .unwrap()
        .is_none());
        let _: () = msg_send![board, releaseGlobally];
    }
}

#[test]
fn reads_valid_explicit_pasteboard_source_bundle_and_rejects_self_or_invalid() {
    assert_eq!(
        valid_source_bundle_id("com.apple.Safari"),
        Some("com.apple.Safari".into())
    );
    assert_eq!(valid_source_bundle_id(nami::APP_BUNDLE_ID), None);
    assert_eq!(valid_source_bundle_id(""), None);
    assert_eq!(valid_source_bundle_id("no-dot"), None);
    assert_eq!(valid_source_bundle_id("com.bad/path"), None);
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.source-bundle.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let _: isize = msg_send![board, clearContents];
        let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![&*item, setString: ns_string!("hello"), forType: ns_string!("public.utf8-plain-text")];
        let _: bool = msg_send![&*item, setString: ns_string!("com.apple.finder"), forType: ns_string!("org.nspasteboard.source")];
        let invalid: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        set_bytes(
            &invalid,
            "org.nspasteboard.source",
            nami::APP_BUNDLE_ID.as_bytes(),
        )
        .unwrap();
        let unrelated: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        set_bytes(&unrelated, "public.utf8-plain-text", b"no source here").unwrap();
        let entries = [
            Retained::as_ptr(&invalid),
            Retained::as_ptr(&unrelated),
            Retained::as_ptr(&item),
        ];
        let items: Retained<AnyObject> =
            msg_send![class!(NSArray), arrayWithObjects: entries.as_ptr(), count: entries.len()];
        let _: bool = msg_send![board, writeObjects: &*items];
        let types: Retained<NSArray<NSString>> = msg_send![board, types];
        assert_eq!(
            pasteboard_source_bundle(board, &types),
            Some("com.apple.finder".into())
        );
        let _: () = msg_send![board, releaseGlobally];
    }
}

fn make_test_rgba_png(width: usize, height: usize, pixel_alpha: u8) -> Vec<u8> {
    unsafe {
        let alloc: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
        let bitmap: Retained<AnyObject> = msg_send![
            alloc,
            initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
            pixelsWide: width as isize,
            pixelsHigh: height as isize,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: ns_string!("NSCalibratedRGBColorSpace"),
            bytesPerRow: (width * 4) as isize,
            bitsPerPixel: 32isize
        ];
        let ptr: *mut u8 = msg_send![&*bitmap, bitmapData];
        let slice = std::slice::from_raw_parts_mut(ptr, width * height * 4);
        for px in slice.as_chunks_mut::<4>().0 {
            *px = [0x30, 0x80, 0xd0, 0xff];
        }
        if pixel_alpha < 255 {
            // Make top-left corner transparent.
            slice[0..4].copy_from_slice(&[0, 0, 0, pixel_alpha]);
        }
        let props: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
        let png: Retained<AnyObject> =
            msg_send![&*bitmap, representationUsingType: 4usize, properties: &*props];
        let len: usize = msg_send![&*png, length];
        let bytes: *const u8 = msg_send![&*png, bytes];
        std::slice::from_raw_parts(bytes, len).to_vec()
    }
}

#[test]
fn enlarge_decode_detects_opaque_vs_transparent() {
    let budget = crate::platform::EnlargedDecodeBudget::edge_only(2560);
    let opaque_png = make_test_rgba_png(16, 12, 255);
    let decoded_opaque = clipboard_image_enlarge_from_bytes(&opaque_png, budget).unwrap();
    assert_eq!(decoded_opaque.pixel_width, 16);
    assert_eq!(decoded_opaque.pixel_height, 12);
    assert!(!decoded_opaque.has_transparency);
    assert!(!decoded_opaque.image.layer_contents_ptr().is_null());

    let transparent_png = make_test_rgba_png(16, 12, 0);
    let decoded_transparent = clipboard_image_enlarge_from_bytes(&transparent_png, budget).unwrap();
    assert_eq!(decoded_transparent.pixel_width, 16);
    assert_eq!(decoded_transparent.pixel_height, 12);
    assert!(decoded_transparent.has_transparency);
    assert!(!decoded_transparent.image.layer_contents_ptr().is_null());

    assert!(clipboard_image_enlarge_from_bytes(b"not an image", budget).is_err());
    assert!(clipboard_image_enlarge_from_bytes(b"", budget).is_err());
}

#[test]
fn enlarged_decode_max_pixels_respects_viewport_and_3_6mp_ceiling() {
    let mbp14 = crate::platform::EnlargedDecodeBudget {
        max_edge: 3840,
        viewport_max_width: 2606,
        viewport_max_height: 1606,
    };
    let fhd_1x = crate::platform::EnlargedDecodeBudget {
        max_edge: 3840,
        viewport_max_width: 1662,
        viewport_max_height: 901,
    };
    let studio_5k = crate::platform::EnlargedDecodeBudget {
        max_edge: 3840,
        viewport_max_width: 4450,
        viewport_max_height: 2435,
    };
    // Normal screenshot fits inside viewport -> 1:1 original pixels untouched.
    assert_eq!(enlarged_decode_max_pixels(1400, 900, mbp14), 1400);
    // Single-axis tall text screenshot stays 1:1 readable up to the 3.6 MP ceiling.
    assert_eq!(enlarged_decode_max_pixels(1200, 3000, mbp14), 3000);
    // Giant 6000x2800 wallpaper on 14" MBP @2x decodes to exact native viewport width (2606)
    // which also stays under 6000 / 2 = 3000 so ImageIO triggers 1/2 JPEG subsampling.
    assert_eq!(enlarged_decode_max_pixels(6000, 2800, mbp14), 2606);
    // Same 6000x2800 wallpaper on 1080p @1x decodes to 1662px (~5 MiB).
    assert_eq!(enlarged_decode_max_pixels(6000, 2800, fhd_1x), 1662);
    // Same 6000x2800 wallpaper on 5K monitor is capped by the 3.6 MP ceiling -> 2777x1296.
    assert_eq!(enlarged_decode_max_pixels(6000, 2800, studio_5k), 2777);
    // Edge-only budget clamps giant 5000x5000 square by 3.6 MP ceiling -> 1897x1897.
    let edge_only = crate::platform::EnlargedDecodeBudget::edge_only(3840);
    assert_eq!(enlarged_decode_max_pixels(5000, 5000, edge_only), 1897);
    // Explicit smaller edge cap is always respected.
    assert_eq!(
        enlarged_decode_max_pixels(
            4000,
            4000,
            crate::platform::EnlargedDecodeBudget::edge_only(1024)
        ),
        1024
    );
}

#[test]
fn image_subsample_factor_selects_safe_power_of_two() {
    assert_eq!(image_subsample_factor(6000, 2800, 2606), Some(2));
    assert_eq!(image_subsample_factor(6000, 2800, 1024), Some(4));
    assert_eq!(image_subsample_factor(6000, 2800, 44), Some(8));
    assert_eq!(image_subsample_factor(6000, 2800, 3001), None);
    assert_eq!(image_subsample_factor(1400, 900, 1400), None);
    // Extreme thin strip avoids subsampling below safe short-edge floor.
    assert_eq!(image_subsample_factor(8000, 6, 44), Some(2));
    assert_eq!(image_subsample_factor(8000, 3, 44), None);
    assert_eq!(image_subsample_factor(0, 100, 44), None);
    assert_eq!(image_subsample_factor(100, 100, 0), None);
}

#[test]
fn thumbnail_subsample_preserves_png_and_jpeg_output() {
    let png = make_test_rgba_png(512, 256, 255);
    let thumb_png = clipboard_image_preview(&png, 64).expect("subsampled PNG thumb");
    assert_eq!(
        crate::platform::image_dimensions(&thumb_png).unwrap(),
        (64, 32)
    );

    // Encode the same test image as JPEG and verify 8x subsampling path decodes cleanly.
    let jpeg = with_image_source_from_bytes(&png, |source| unsafe {
        let img = create_thumbnail_cg_image(source, 512)?;
        encode_cg_image_jpeg(img.0, 0.85)
    })
    .expect("jpeg encode");
    let thumb_jpg = clipboard_image_preview(&jpeg, 64).expect("subsampled JPEG thumb");
    assert_eq!(
        crate::platform::image_dimensions(&thumb_jpg).unwrap(),
        (64, 32)
    );
}

#[test]
fn bgra_top_down_rasterization_preserves_orientation_and_alpha() {
    // Build an 8x8 PNG with top half opaque red, bottom half opaque blue, top-left transparent.
    let png = objc2::rc::autoreleasepool(|_| unsafe {
        let alloc: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
        let bitmap: Option<Retained<AnyObject>> = msg_send![
            alloc,
            initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
            pixelsWide: 8isize,
            pixelsHigh: 8isize,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: ns_string!("NSCalibratedRGBColorSpace"),
            bytesPerRow: 32isize,
            bitsPerPixel: 32isize
        ];
        let bitmap = bitmap.unwrap();
        let ptr: *mut u8 = msg_send![&*bitmap, bitmapData];
        let slice = std::slice::from_raw_parts_mut(ptr, 8 * 8 * 4);
        for y in 0..8usize {
            for x in 0..8usize {
                let off = (y * 8 + x) * 4;
                if x == 0 && y == 0 {
                    slice[off..off + 4].copy_from_slice(&[0, 0, 0, 0]);
                } else if y < 4 {
                    slice[off..off + 4].copy_from_slice(&[255, 0, 0, 255]);
                } else {
                    slice[off..off + 4].copy_from_slice(&[0, 0, 255, 255]);
                }
            }
        }
        let props: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
        let data: Retained<AnyObject> =
            msg_send![&*bitmap, representationUsingType: 4usize, properties: &*props];
        let len: usize = msg_send![&*data, length];
        let bytes: *const u8 = msg_send![&*data, bytes];
        std::slice::from_raw_parts(bytes, len).to_vec()
    });

    let pixels = with_image_source_from_bytes(&png, |source| unsafe {
        let img = create_thumbnail_cg_image(source, 8)?;
        let cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        let cs = ImageHandle(cs);
        let mut bgra = vec![0xAAu8; 8 * 8 * 4];
        let ctx = CGBitmapContextCreate(
            bgra.as_mut_ptr().cast(),
            8,
            8,
            8,
            8 * 4,
            cs.0,
            CG_BITMAP_BGRA_PREMULTIPLIED_LITTLE,
        );
        assert!(!ctx.is_null());
        let ctx = ImageHandle(ctx.cast());
        let rect = objc2_foundation::NSRect::new(
            objc2_foundation::NSPoint::new(0.0, 0.0),
            objc2_foundation::NSSize::new(8.0, 8.0),
        );
        CGContextClearRect(ctx.0.cast_mut(), rect);
        CGContextDrawImage(ctx.0.cast_mut(), rect, img.0);
        drop(ctx);
        Ok(bgra)
    })
    .unwrap();

    // Top-left (row 0, col 0) is cleared transparent.
    assert_eq!(&pixels[0..4], &[0, 0, 0, 0]);
    // Top row (row 0, col 4) is red in BGRA little-endian -> B~0, G~0, R>200, A=255.
    let top_px = &pixels[4 * 4..5 * 4];
    assert!(top_px[2] > 200 && top_px[0] < 30 && top_px[3] == 255);
    // Bottom row (row 7, col 4) is blue in BGRA little-endian -> B>200, R<30, A=255.
    let bot_off = (7 * 8 + 4) * 4;
    let bot_px = &pixels[bot_off..bot_off + 4];
    assert!(bot_px[0] > 200 && bot_px[2] < 30 && bot_px[3] == 255);
}

#[test]
fn capture_size_limits_skip_oversized_pasteboard_items_cleanly() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.capture-size-limit.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let small_limits = CaptureSizeLimits {
            max_text_bytes: Some(32),
            max_image_bytes: Some(16),
            skip_over_hard_limit: true,
        };

        // 1. Oversized plain text is silently skipped (Ok(None)).
        let _: isize = msg_send![board, clearContents];
        let big_text = NSString::from_str(&"x".repeat(33));
        let _: bool =
            msg_send![board, setString: &*big_text, forType: ns_string!("public.utf8-plain-text")];
        let initial = version(board);
        assert_eq!(
            read_version(board, initial, &|_| false, small_limits),
            Ok(None)
        );

        // 2. Small plain text paired with oversized HTML falls back to plain text.
        let _: isize = msg_send![board, clearContents];
        let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![&*item, setString: ns_string!("hello"), forType: ns_string!("public.utf8-plain-text")];
        let big_html = objc2_foundation::NSData::with_bytes(&[b'h'; 33]);
        let _: bool = msg_send![&*item, setData: &*big_html, forType: ns_string!("public.html")];
        let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
        let _: bool = msg_send![board, writeObjects: &*items];
        let initial = version(board);
        assert_eq!(
            read_version(board, initial, &|_| false, small_limits)
                .unwrap()
                .map(|(_, payload)| payload),
            Some(ClipboardPayload::Text("hello".into()))
        );

        // 3. Small plain text paired with oversized RTF falls back to plain text;
        //    if HTML fits while RTF exceeds the limit, HTML is preserved.
        let _: isize = msg_send![board, clearContents];
        let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![&*item, setString: ns_string!("hello"), forType: ns_string!("public.utf8-plain-text")];
        let big_rtf = objc2_foundation::NSData::with_bytes(&[b'r'; 33]);
        let _: bool = msg_send![&*item, setData: &*big_rtf, forType: ns_string!("public.rtf")];
        let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
        let _: bool = msg_send![board, writeObjects: &*items];
        let initial = version(board);
        assert_eq!(
            read_version(board, initial, &|_| false, small_limits)
                .unwrap()
                .map(|(_, payload)| payload),
            Some(ClipboardPayload::Text("hello".into()))
        );

        let _: isize = msg_send![board, clearContents];
        let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![&*item, setString: ns_string!("hello"), forType: ns_string!("public.utf8-plain-text")];
        let small_html = objc2_foundation::NSData::with_bytes(b"<p>hello</p>");
        let _: bool = msg_send![&*item, setData: &*small_html, forType: ns_string!("public.html")];
        let _: bool = msg_send![&*item, setData: &*big_rtf, forType: ns_string!("public.rtf")];
        let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
        let _: bool = msg_send![board, writeObjects: &*items];
        let initial = version(board);
        assert_eq!(
            read_version(board, initial, &|_| false, small_limits)
                .unwrap()
                .map(|(_, payload)| payload),
            Some(ClipboardPayload::RichText {
                text: "hello".into(),
                formatting: ClipboardTextFormatting {
                    html: Some(b"<p>hello</p>".to_vec()),
                    rtf: None,
                },
            })
        );

        // 4. HTML > 1 MiB within the user's 4 MiB limit is preserved (aligned with MAX_TEXT_BYTES);
        //    HTML above MAX_RICH_TEXT_BYTES (16 MiB) still falls back to plain text.
        let _: isize = msg_send![board, clearContents];
        let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![&*item, setString: ns_string!("large-rich"), forType: ns_string!("public.utf8-plain-text")];
        let two_mib_html = vec![b'a'; 2 * 1024 * 1024];
        let two_mib_data = objc2_foundation::NSData::with_bytes(&two_mib_html);
        let _: bool =
            msg_send![&*item, setData: &*two_mib_data, forType: ns_string!("public.html")];
        let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
        let _: bool = msg_send![board, writeObjects: &*items];
        let initial = version(board);
        assert_eq!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::from_mb(4, 32)
            )
            .unwrap()
            .map(|(_, payload)| payload),
            Some(ClipboardPayload::RichText {
                text: "large-rich".into(),
                formatting: ClipboardTextFormatting {
                    html: Some(two_mib_html),
                    rtf: None,
                },
            })
        );

        let _: isize = msg_send![board, clearContents];
        let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![&*item, setString: ns_string!("fallback"), forType: ns_string!("public.utf8-plain-text")];
        let over_hard_rich =
            objc2_foundation::NSData::with_bytes(&vec![b'a'; MAX_RICH_TEXT_BYTES + 1]);
        let _: bool =
            msg_send![&*item, setData: &*over_hard_rich, forType: ns_string!("public.html")];
        let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
        let _: bool = msg_send![board, writeObjects: &*items];
        let initial = version(board);
        assert_eq!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::from_mb(16, 32)
            )
            .unwrap()
            .map(|(_, payload)| payload),
            Some(ClipboardPayload::Text("fallback".into()))
        );

        // 5. Oversized image skips cleanly without falling through to accompanying plain text.
        let _: isize = msg_send![board, clearContents];
        let png = objc2_foundation::NSData::with_bytes(&[1u8; 17]);
        let _: bool = msg_send![board, setData: &*png, forType: ns_string!("public.png")];
        let _: bool = msg_send![board, setString: ns_string!("https://example.com/a.png"), forType: ns_string!("public.utf8-plain-text")];
        let initial = version(board);
        assert_eq!(
            read_version(board, initial, &|_| false, small_limits),
            Ok(None)
        );

        // 6. Local file copies (public.file-url) are unaffected by image capture size limits.
        let paths = vec![std::env::temp_dir()
            .to_string_lossy()
            .trim_end_matches('/')
            .to_owned()];
        write(board, &ClipboardPayload::Files(paths.clone())).unwrap();
        let _: bool = msg_send![board, setData: &*png, forType: ns_string!("public.png")];
        let initial = version(board);
        assert_eq!(
            read_version(board, initial, &|_| false, small_limits)
                .unwrap()
                .map(|(_, payload)| payload),
            Some(ClipboardPayload::Files(paths))
        );

        let _: () = msg_send![board, releaseGlobally];
    }
}

#[test]
fn public_url_falls_back_only_when_plain_text_is_missing_and_excludes_file_urls() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.test.public-url.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];

        // 1. Only public.url (web URL) promotes to plain Text payload.
        let _: isize = msg_send![board, clearContents];
        let _: bool = msg_send![board, setString: ns_string!("https://example.com/from-url"), forType: ns_string!("public.url")];
        let initial = version(board);
        assert_eq!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict()
            )
            .unwrap()
            .map(|(_, payload)| payload),
            Some(ClipboardPayload::Text(
                "https://example.com/from-url".into()
            ))
        );

        // 2. When plain text is present (e.g. anchored hyperlink), keep plain text untouched.
        let _: isize = msg_send![board, clearContents];
        let _: bool = msg_send![board, setString: ns_string!("Anchor label"), forType: ns_string!("public.utf8-plain-text")];
        let _: bool = msg_send![board, setString: ns_string!("https://example.com/from-url"), forType: ns_string!("public.url")];
        let initial = version(board);
        assert_eq!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict()
            )
            .unwrap()
            .map(|(_, payload)| payload),
            Some(ClipboardPayload::Text("Anchor label".into()))
        );

        // 3. file:// and javascript: in public.url are never promoted to link text.
        for blocked in ["file:///tmp/example.txt", "javascript:alert(1)"] {
            let _: isize = msg_send![board, clearContents];
            let ns = NSString::from_str(blocked);
            let _: bool = msg_send![board, setString: &*ns, forType: ns_string!("public.url")];
            let initial = version(board);
            assert_eq!(
                read_version(
                    board,
                    initial,
                    &|_| false,
                    CaptureSizeLimits::unbounded_strict()
                ),
                Ok(None),
                "expected {blocked} to be ignored"
            );
        }

        let _: () = msg_send![board, releaseGlobally];
    }
}

#[test]
fn truncated_images_do_not_preempt_plain_text() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.truncated.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let png = include_bytes!("../../../icons/icon.png");
        let cases: [(&str, &[u8]); 5] = [
            ("public.png", &png[..8]),
            ("public.png", &png[..png.len() - 12]),
            ("public.tiff", b"II*\0\x08\0\0\0\x01\0"),
            ("org.webmproject.webp", b"RIFF\x18\0\0\0WEBP"),
            ("com.compuserve.gif", b"GIF89a\x01\0\x01\0"),
        ];
        let results = cases.map(|(kind, bytes)| {
            let _: isize = msg_send![board, clearContents];
            let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
            set_bytes(&item, kind, bytes).unwrap();
            set_bytes(&item, "public.utf8-plain-text", b"recovered text").unwrap();
            let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
            let _: bool = msg_send![board, writeObjects: &*items];
            read(board).map(|capture| capture.map(|(_, payload)| payload))
        });
        let _: () = msg_send![board, releaseGlobally];
        for ((kind, _), result) in cases.into_iter().zip(results) {
            assert!(
                matches!(result, Ok(Some(ClipboardPayload::Text(text))) if text == "recovered text"),
                "{kind}"
            );
        }
    }
}

#[test]
fn merged_pasteboard_text_takes_precedence_over_item_formatting() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.merged-body.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let cases = [
            b"<p>first item</p>".as_slice(),
            b"<p>first item</p><p>second item</p>".as_slice(),
        ];
        let results = cases.map(|html| {
                let _: isize = msg_send![board, clearContents];
                let first: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
                let second: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
                set_bytes(&first, "public.utf8-plain-text", b"first item").unwrap();
                set_bytes(&first, "public.html", html).unwrap();
                set_bytes(&second, "public.utf8-plain-text", b"second item").unwrap();
                set_bytes(&second, "public.rtf", br"{\rtf1 second item}").unwrap();
                let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObjects: [Retained::as_ptr(&first), Retained::as_ptr(&second)].as_ptr(), count: 2usize];
                let _: bool = msg_send![board, writeObjects: &*items];
                read(board).map(|capture| capture.map(|(_, payload)| payload))
            });
        let _: () = msg_send![board, releaseGlobally];
        let text = "first item\nsecond item".to_owned();
        assert_eq!(
            results,
            [
                Ok(Some(ClipboardPayload::Text(text.clone()))),
                Ok(Some(ClipboardPayload::Text(text)))
            ]
        );
    }
}

#[test]
fn invalid_utf8_uses_valid_pasteboard_candidates_or_keeps_encoding_error() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.invalid-utf8.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let html = b"<p>recovered text</p>";
        let url = b"https://example.com/fallback";
        let png = include_bytes!("../../../icons/icon.png");
        let cases: [(&str, &[u8], bool); 5] = [
            ("public.html", html, false),
            ("public.url", url, false),
            ("public.png", png, true),
            ("public.utf8-plain-text", b"next item", false),
            ("", b"", false),
        ];
        let results = cases.map(|(kind, bytes, office)| {
                let _: isize = msg_send![board, clearContents];
                let first: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
                let mut entries = vec![Retained::as_ptr(&first)];
                let second: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
                set_bytes(&first, "public.utf8-plain-text", b"\xff").unwrap();
                match kind {
                    "public.utf8-plain-text" => {
                        set_bytes(&second, kind, bytes).unwrap();
                        entries.push(Retained::as_ptr(&second));
                    }
                    "" => {}
                    _ => set_bytes(&first, kind, bytes).unwrap(),
                }
                let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObjects: entries.as_ptr(), count: entries.len()];
                let _: bool = msg_send![board, writeObjects: &*items];
                read_version_with_options(board, version(board), &|_| false, CaptureSizeLimits::unbounded_strict(), office)
                    .map(|capture| capture.map(|(_, payload)| payload))
            });
        let _: () = msg_send![board, releaseGlobally];
        assert_eq!(
            results[0],
            Ok(Some(ClipboardPayload::RichText {
                text: "recovered text".into(),
                formatting: ClipboardTextFormatting {
                    html: Some(html.to_vec()),
                    rtf: None
                },
            }))
        );
        assert_eq!(
            results[1],
            Ok(Some(ClipboardPayload::Text(
                "https://example.com/fallback".into()
            )))
        );
        assert!(
            matches!(&results[2], Ok(Some(ClipboardPayload::Image { bytes, extension })) if bytes == png && extension == "png")
        );
        assert_eq!(
            results[3],
            Ok(Some(ClipboardPayload::Text("next item".into())))
        );
        assert_eq!(results[4], Err("clipboard_text_encoding"));
    }
}

#[test]
fn rtf_and_html_fallbacks_work_without_plain_text_and_merge_multi_item_pasteboards() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.test.rich-fallback.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];

        // 1. RTF-only pasteboard (GBK Cocoa RTF without public.utf8-plain-text) falls back via native NSAttributedString.
        let rtf_bytes = br#"{\rtf1\ansi\ansicpg936\cocoartf2908{\fonttbl\f0\fnil\fcharset134 PingFangSC-Regular;}\f0 \'d3\'c3\'d3\'da\'b2\'e2\'ca\'d4 Nami}"#;
        let rtf_data: Retained<AnyObject> = msg_send![
            class!(NSData),
            dataWithBytes: rtf_bytes.as_ptr() as *const std::ffi::c_void,
            length: rtf_bytes.len()
        ];
        let _: isize = msg_send![board, clearContents];
        let _: bool = msg_send![board, setData: &*rtf_data, forType: ns_string!("public.rtf")];
        let initial = version(board);
        let captured = read_version(
            board,
            initial,
            &|_| false,
            CaptureSizeLimits::unbounded_strict(),
        )
        .unwrap()
        .map(|(_, payload)| payload);
        match captured {
            Some(ClipboardPayload::RichText { text, formatting }) => {
                assert_eq!(text.trim(), "用于测试 Nami");
                assert_eq!(formatting.rtf.as_deref(), Some(rtf_bytes.as_slice()));
                assert_eq!(formatting.html, None);
            }
            other => panic!("expected RichText fallback from RTF, got {other:?}"),
        }

        // 2. HTML-only pasteboard (without public.utf8-plain-text) falls back offline via pure-Rust extractor.
        let html_bytes = br#"<p>Offline <b>HTML</b></p><table><tr><td>A</td><td>B</td></tr></table><img src="https://unreachable.invalid/x.png">"#;
        let html_data: Retained<AnyObject> = msg_send![
            class!(NSData),
            dataWithBytes: html_bytes.as_ptr() as *const std::ffi::c_void,
            length: html_bytes.len()
        ];
        let _: isize = msg_send![board, clearContents];
        let _: bool = msg_send![board, setData: &*html_data, forType: ns_string!("public.html")];
        let initial = version(board);
        let captured = read_version(
            board,
            initial,
            &|_| false,
            CaptureSizeLimits::unbounded_strict(),
        )
        .unwrap()
        .map(|(_, payload)| payload);
        match captured {
            Some(ClipboardPayload::RichText { text, formatting }) => {
                assert!(text.contains("Offline HTML"));
                assert!(text.contains("A\tB"));
                assert_eq!(formatting.html.as_deref(), Some(html_bytes.as_slice()));
            }
            other => panic!("expected RichText fallback from HTML, got {other:?}"),
        }

        // 3. Multi-item pasteboard (e.g. BBEdit/Edge) merges plain text from item 0 with HTML from item 1.
        let _: isize = msg_send![board, clearContents];
        let item0: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![&*item0, setString: ns_string!("Multi item plain"), forType: ns_string!("public.utf8-plain-text")];
        let item1: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![&*item1, setData: &*html_data, forType: ns_string!("public.html")];
        let items: Retained<AnyObject> = msg_send![
            class!(NSArray),
            arrayWithObjects: [Retained::as_ptr(&item0), Retained::as_ptr(&item1)].as_ptr(),
            count: 2usize
        ];
        let _: bool = msg_send![board, writeObjects: &*items];
        let initial = version(board);
        let captured = read_version(
            board,
            initial,
            &|_| false,
            CaptureSizeLimits::unbounded_strict(),
        )
        .unwrap()
        .map(|(_, payload)| payload);
        match captured {
            Some(ClipboardPayload::RichText { text, formatting }) => {
                assert_eq!(text, "Multi item plain");
                assert_eq!(formatting.html.as_deref(), Some(html_bytes.as_slice()));
            }
            other => panic!("expected merged multi-item RichText, got {other:?}"),
        }

        let _: () = msg_send![board, releaseGlobally];
    }
}

#[test]
fn rich_probe_checks_each_declared_type_once_per_board_and_item() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.rich-probe.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        write(
            board,
            &ClipboardPayload::RichText {
                text: "Example".into(),
                formatting: ClipboardTextFormatting {
                    html: Some(b"<b>Example</b>".to_vec()),
                    rtf: None,
                },
            },
        )
        .unwrap();
        let checks = std::cell::Cell::new(0);
        let probe = probe_clipboard_rich_settle_on_board(
            board,
            &|ty| {
                if ty == "public.html" {
                    checks.set(checks.get() + 1);
                }
                false
            },
            None,
            |_| true,
        )
        .unwrap()
        .unwrap();
        let _: () = msg_send![board, releaseGlobally];
        assert!(probe.has_html);
        assert_eq!(checks.get(), 2);
    }
}

#[test]
fn rich_sample_is_limited_and_cannot_cross_versions() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.rich-sample.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let rich = ClipboardPayload::RichText {
            text: "Example".into(),
            formatting: ClipboardTextFormatting {
                html: Some(b"<b>Example</b>".to_vec()),
                rtf: None,
            },
        };
        let initial = write(board, &rich).unwrap();
        let sample = || {
            let mut data = None;
            let probe = probe_rich_with_sample(board, &|_| false, None, &mut data, |_| true)
                .unwrap()
                .unwrap();
            assert_eq!(probe.text_len, Some(7));
            assert!(data.is_some());
            data
        };
        let limits = CaptureSizeLimits::unbounded_strict();
        let result =
            read_version_step(board, initial, &|_| false, limits, false, sample(), None).unwrap();
        assert_eq!(result, Some((initial, rich)));
        let small = CaptureSizeLimits {
            max_text_bytes: Some(6),
            ..limits
        };
        assert_eq!(
            read_version_step(board, initial, &|_| false, small, false, sample(), None),
            Ok(None)
        );
        assert_eq!(
            read_version_step(
                board,
                initial,
                &|ty| ty == "public.html",
                limits,
                false,
                sample(),
                None
            ),
            Ok(None)
        );
        let previous = sample();
        let next = write(board, &ClipboardPayload::Text("New".into())).unwrap();
        let stale = read_version_step(board, next, &|_| false, limits, false, previous, None);
        let _: () = msg_send![board, releaseGlobally];
        assert_eq!(stale, Err("clipboard_changed"));
    }
}

#[test]
fn rich_settle_probe_detects_webkit_multi_step_write_on_same_change_count() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.test.rich-settle.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];

        // 1. Plain-text-only pasteboard returns None (atomic, zero settle delay).
        let _: isize = msg_send![board, clearContents];
        let _: bool = msg_send![board, setString: ns_string!("plain only"), forType: ns_string!("public.utf8-plain-text")];
        assert_eq!(
            probe_clipboard_rich_settle_on_board(board, &|_| false, None, |_| true).unwrap(),
            None
        );

        // 2. WebKit-style declareTypes([rtf, html, string]) + setData(rtf) ONLY:
        // changeCount increments once, declared public.html is still nil while macOS would synthesize
        // an intermediate RTF->UTF8 plain-text fallback if read prematurely.
        let declared_types: Retained<AnyObject> = msg_send![
            class!(NSArray),
            arrayWithObjects: [
                Retained::as_ptr(&NSString::from_str("public.rtf")) as *const AnyObject,
                Retained::as_ptr(&NSString::from_str("public.html")) as *const AnyObject,
                Retained::as_ptr(&NSString::from_str("public.utf8-plain-text")) as *const AnyObject,
            ].as_ptr(),
            count: 3usize
        ];
        let cc_declared: isize =
            msg_send![board, declareTypes: &*declared_types, owner: std::ptr::null::<AnyObject>()];
        let rtf_bytes = br#"{\rtf1\ansi INTERMEDIATE_RTF_SYNTHESIZED}"#;
        let rtf_data: Retained<AnyObject> = msg_send![
            class!(NSData),
            dataWithBytes: rtf_bytes.as_ptr() as *const std::ffi::c_void,
            length: rtf_bytes.len()
        ];
        let _: bool = msg_send![board, setData: &*rtf_data, forType: ns_string!("public.rtf")];
        assert_eq!(version(board), cc_declared as i64);

        assert_eq!(
            probe_clipboard_rich_settle_on_board(board, &|_| false, None, |_| false).unwrap(),
            None
        );
        assert_eq!(
            probe_clipboard_rich_settle_on_board(board, &|_| false, None, |_| false).unwrap(),
            None,
            "excluded sources must not start the settle loop"
        );
        let mid_probe = probe_clipboard_rich_settle_on_board(board, &|_| false, None, |_| true)
            .unwrap()
            .expect("rich pasteboard must produce settle probe");
        assert_eq!(mid_probe.version, cc_declared as i64);
        assert!(mid_probe.incomplete_declared_data);
        assert!(mid_probe.has_rtf);
        assert!(!mid_probe.has_html);
        assert_eq!(mid_probe.text_len, None);

        // 3. WebKit writes HTML on the same changeCount before final setString:
        let html_bytes = b"<table><tr><td>1-A</td><td>Active</td></tr></table>";
        let html_data: Retained<AnyObject> = msg_send![
            class!(NSData),
            dataWithBytes: html_bytes.as_ptr() as *const std::ffi::c_void,
            length: html_bytes.len()
        ];
        let _: bool = msg_send![board, setData: &*html_data, forType: ns_string!("public.html")];
        assert_eq!(version(board), cc_declared as i64);

        let after_html =
            probe_clipboard_rich_settle_on_board(board, &|_| false, Some(mid_probe), |_| {
                panic!("repeated source lookup for unchanged version")
            })
            .unwrap()
            .expect("probe after html");
        assert!(!after_html.incomplete_declared_data);
        assert!(after_html.has_html);
        assert!(after_html.has_rtf);
        assert!(after_html.text_len.is_some());

        // 4. WebKit finishes with final plain text on the exact same changeCount:
        let _: bool = msg_send![board, setString: ns_string!("1-A\tActive"), forType: ns_string!("public.utf8-plain-text")];
        assert_eq!(version(board), cc_declared as i64);

        let final_probe =
            probe_clipboard_rich_settle_on_board(board, &|_| false, Some(after_html), |_| true)
                .unwrap()
                .expect("probe after final string");
        assert!(!final_probe.incomplete_declared_data);
        assert_eq!(final_probe.text_len, Some("1-A\tActive".len()));
        assert_ne!(final_probe.text_edge_hash, after_html.text_edge_hash);

        let captured = read_version(
            board,
            cc_declared as i64,
            &|_| false,
            CaptureSizeLimits::unbounded_strict(),
        )
        .unwrap()
        .map(|(_, payload)| payload);
        match captured {
            Some(ClipboardPayload::RichText { text, .. }) => assert_eq!(text, "1-A\tActive"),
            other => panic!("expected final plain text, got {other:?}"),
        }

        let _: () = msg_send![board, releaseGlobally];
    }
}

#[test]
fn square_icon_thumb_trims_transparent_padding_and_crops_cover_to_exact_44() {
    let dir = std::env::temp_dir().join(format!(
        "nami-square-thumb-test-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // Helper to build a synthetic RGBA8 PNG of (w x h) via CoreGraphics + ImageIO.
    let write_rgba_png = |path: &std::path::Path, w: usize, h: usize, pixels: &mut [u8]| {
        unsafe {
            let cs = ImageHandle(CGColorSpaceCreateDeviceRGB());
            let ctx = ImageHandle(
                CGBitmapContextCreate(
                    pixels.as_mut_ptr().cast(),
                    w,
                    h,
                    8,
                    w * 4,
                    cs.0,
                    1, // kCGImageAlphaPremultipliedLast
                )
                .cast(),
            );
            let img = ImageHandle(CGBitmapContextCreateImage(ctx.0.cast_mut()));
            let png = encode_cg_image_png(img.0).unwrap();
            std::fs::write(path, png).unwrap();
        }
    };

    // 1. Wide 160x80 opaque image: center 80x80 is pure red, left/right 40px wings are blue.
    let wide_path = dir.join("wide.png");
    let mut wide_px = vec![0u8; 160 * 80 * 4];
    for y in 0..80 {
        for x in 0..160 {
            let off = (y * 160 + x) * 4;
            if (40..120).contains(&x) {
                wide_px[off..off + 4].copy_from_slice(&[255, 0, 0, 255]);
            } else {
                wide_px[off..off + 4].copy_from_slice(&[0, 0, 255, 255]);
            }
        }
    }
    write_rgba_png(&wide_path, 160, 80, &mut wide_px);
    let wide_thumb = clipboard_square_icon_thumb_from_path(&wide_path, 44, true).unwrap();
    assert_eq!(wide_thumb.mime, "image/jpeg");
    assert_eq!(
        crate::platform::image_dimensions(&wide_thumb.bytes).unwrap(),
        (44, 44)
    );

    // 2. Transparent 120x120 PNG with a solid 40x40 green square centered inside transparent padding.
    // After trimming outer transparency, the green square should expand to fill the 44x44 output
    // (including near the corners at (4,4) and (39,39) which were fully transparent in the source).
    let padded_path = dir.join("padded.png");
    let mut padded_px = vec![0u8; 120 * 120 * 4];
    for y in 40..80 {
        for x in 40..80 {
            let off = (y * 120 + x) * 4;
            padded_px[off..off + 4].copy_from_slice(&[0, 220, 0, 255]);
        }
    }
    write_rgba_png(&padded_path, 120, 120, &mut padded_px);
    let trimmed = clipboard_square_icon_thumb_from_path(&padded_path, 44, true).unwrap();
    assert_eq!(
        crate::platform::image_dimensions(&trimmed.bytes).unwrap(),
        (44, 44)
    );
    unsafe {
        let data: Retained<AnyObject> = msg_send![
            class!(NSData),
            dataWithBytes: trimmed.bytes.as_ptr(),
            length: trimmed.bytes.len()
        ];
        let source = ImageHandle(CGImageSourceCreateWithData(
            (&*data as *const AnyObject).cast(),
            std::ptr::null(),
        ));
        let decoded = create_thumbnail_cg_image_at_index(source.0, 0, 44).unwrap();
        let cs = ImageHandle(CGColorSpaceCreateDeviceRGB());
        let mut decoded_px = vec![0u8; 44 * 44 * 4];
        let ctx = ImageHandle(
            CGBitmapContextCreate(decoded_px.as_mut_ptr().cast(), 44, 44, 8, 44 * 4, cs.0, 1)
                .cast(),
        );
        let rect = objc2_foundation::NSRect::new(
            objc2_foundation::NSPoint::new(0.0, 0.0),
            objc2_foundation::NSSize::new(44.0, 44.0),
        );
        CGContextDrawImage(ctx.0.cast_mut(), rect, decoded.0);
        for (x, y) in [(4usize, 4usize), (22, 22), (39, 39)] {
            let off = (y * 44 + x) * 4;
            assert!(
                decoded_px[off + 1] > 180 && decoded_px[off + 3] > 240,
                "trimmed green square should fill ({x},{y}), got {:?}",
                &decoded_px[off..off + 4]
            );
        }
    }

    // 3. PNG with interior transparent hole (donut) keeps PNG output and exact 44x44 dimensions.
    let hole_path = dir.join("hole.png");
    let mut hole_px = vec![0u8; 88 * 88 * 4];
    for y in 0..88 {
        for x in 0..88 {
            let off = (y * 88 + x) * 4;
            let inside_hole = (24..64).contains(&x) && (24..64).contains(&y);
            if !inside_hole {
                hole_px[off..off + 4].copy_from_slice(&[20, 120, 240, 255]);
            }
        }
    }
    write_rgba_png(&hole_path, 88, 88, &mut hole_px);
    let hole_thumb = clipboard_square_icon_thumb_from_path(&hole_path, 44, true).unwrap();
    assert_eq!(hole_thumb.mime, "image/png");
    assert_eq!(
        crate::platform::image_dimensions(&hole_thumb.bytes).unwrap(),
        (44, 44)
    );

    // 4. Fully transparent PNG falls back cleanly without panicking.
    let blank_path = dir.join("blank.png");
    let mut blank_px = vec![0u8; 64 * 64 * 4];
    write_rgba_png(&blank_path, 64, 64, &mut blank_px);
    let blank_thumb = clipboard_square_icon_thumb_from_path(&blank_path, 44, true).unwrap();
    assert_eq!(blank_thumb.mime, "image/png");
    assert_eq!(
        crate::platform::image_dimensions(&blank_thumb.bytes).unwrap(),
        (44, 44)
    );

    // Pure helper sanity checks.
    assert_eq!(find_non_transparent_bounds(&[], 0, 0), None);
    assert_eq!(centered_square_crop(10, 20, 80, 40), (30, 20, 40));
    assert_eq!(centered_square_crop(5, 10, 30, 70), (5, 30, 30));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn normalize_favicon_trims_transparent_padding_and_preserves_aspect_without_clipping() {
    let make_png = |w: usize, h: usize, pixels: &mut [u8]| -> Vec<u8> {
        unsafe {
            let cs = ImageHandle(CGColorSpaceCreateDeviceRGB());
            let ctx = create_rgba_bitmap_context(pixels, w, h, cs.0).unwrap();
            let img = ImageHandle(CGBitmapContextCreateImage(ctx.0.cast_mut()));
            encode_cg_image_png(img.0).unwrap()
        }
    };
    let decode_44 = |bytes: &[u8]| -> Vec<u8> {
        unsafe {
            let data: Retained<AnyObject> = msg_send![
                class!(NSData),
                dataWithBytes: bytes.as_ptr(),
                length: bytes.len()
            ];
            let source = ImageHandle(CGImageSourceCreateWithData(
                (&*data as *const AnyObject).cast(),
                std::ptr::null(),
            ));
            let decoded = create_thumbnail_cg_image_at_index(source.0, 0, 44).unwrap();
            let cs = ImageHandle(CGColorSpaceCreateDeviceRGB());
            let mut out = vec![0u8; 44 * 44 * 4];
            let ctx = create_rgba_bitmap_context(&mut out, 44, 44, cs.0).unwrap();
            let rect = objc2_foundation::NSRect::new(
                objc2_foundation::NSPoint::new(0.0, 0.0),
                objc2_foundation::NSSize::new(44.0, 44.0),
            );
            CGContextDrawImage(ctx.0.cast_mut(), rect, decoded.0);
            out
        }
    };

    // 1. Off-center top-heavy transparent-padded circle (radius 18 at center (48, 32) in 96x96):
    // trimming removes outer padding so the circle fills the full 44x44 diameter as PNG.
    let mut circle_px = vec![0u8; 96 * 96 * 4];
    for y in 0..96usize {
        for x in 0..96usize {
            let dx = x as isize - 48;
            let dy = y as isize - 32;
            if dx * dx + dy * dy <= 18 * 18 {
                let off = (y * 96 + x) * 4;
                circle_px[off..off + 4].copy_from_slice(&[240, 60, 40, 255]);
            }
        }
    }
    let circle_png = make_png(96, 96, &mut circle_px);
    let circle_norm = normalize_link_preview_image(
        &circle_png,
        44,
        Some(44),
        crate::platform::LinkPreviewImageKind::Favicon,
    )
    .unwrap();
    assert_eq!((circle_norm.width, circle_norm.height), (44, 44));
    assert!(circle_norm.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let decoded_circle = decode_44(&circle_norm.bytes);
    // Center and near-cardinal edges should be filled red, while corner (0,0) stays transparent.
    for (x, y) in [(22usize, 22usize), (22, 4), (22, 39), (4, 22), (39, 22)] {
        let off = (y * 44 + x) * 4;
        assert!(
            decoded_circle[off] > 180 && decoded_circle[off + 3] > 220,
            "trimmed circle should fill ({x},{y}), got {:?}",
            &decoded_circle[off..off + 4]
        );
    }
    assert!(
        decoded_circle[3] < 20,
        "circle corner (0,0) must remain transparent"
    );

    // 2. Wide 2:1 transparent logo (64x32 inside 96x96) stays contain-centered (44x22) without clipping edges.
    let mut wide_px = vec![0u8; 96 * 96 * 4];
    for y in 32..64 {
        for x in 16..80 {
            let off = (y * 96 + x) * 4;
            wide_px[off..off + 4].copy_from_slice(&[30, 140, 250, 255]);
        }
    }
    let wide_png = make_png(96, 96, &mut wide_px);
    let wide_norm = normalize_link_preview_image(
        &wide_png,
        44,
        Some(44),
        crate::platform::LinkPreviewImageKind::Favicon,
    )
    .unwrap();
    assert_eq!((wide_norm.width, wide_norm.height), (44, 44));
    assert!(wide_norm.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let decoded_wide = decode_44(&wide_norm.bytes);
    // Left & right midpoints filled; top & bottom margins transparent.
    assert!(decoded_wide[(22 * 44 + 2) * 4 + 3] > 220);
    assert!(decoded_wide[(22 * 44 + 41) * 4 + 3] > 220);
    assert!(decoded_wide[(2 * 44 + 22) * 4 + 3] < 20);
    assert!(decoded_wide[(41 * 44 + 22) * 4 + 3] < 20);

    // 3. Opaque 64x64 square favicon encodes as compact JPEG at exact 44x44.
    let mut opaque_px = vec![0u8; 64 * 64 * 4];
    for px in opaque_px.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[32, 96, 220, 255]);
    }
    let opaque_png = make_png(64, 64, &mut opaque_px);
    let opaque_norm = normalize_link_preview_image(
        &opaque_png,
        44,
        Some(44),
        crate::platform::LinkPreviewImageKind::Favicon,
    )
    .unwrap();
    assert_eq!((opaque_norm.width, opaque_norm.height), (44, 44));
    assert!(opaque_norm.bytes.starts_with(&[0xFF, 0xD8, 0xFF]));

    assert_eq!(contain_centered_rect(80, 40, 44), (0, 11, 44, 22));
    assert_eq!(contain_centered_rect(40, 80, 44), (11, 0, 22, 44));
}

#[test]
fn pre_copy_pasteboard_size_limit_filtering_preserves_image_and_text_bounds() {
    use nami::clipboard::BYTES_PER_MIB;

    // 0 bytes short-circuits before calling NSData.bytes or allocating a Vec.
    assert_eq!(
        check_pasteboard_data_limits(0, Some(BYTES_PER_MIB), MAX_IMAGE_BYTES, true),
        PasteboardLimitDecision::Empty
    );

    // User-configured 1-64 MiB image capture limits are enforced before copying.
    assert_eq!(
        check_pasteboard_data_limits(BYTES_PER_MIB, Some(BYTES_PER_MIB), MAX_IMAGE_BYTES, true),
        PasteboardLimitDecision::Accept
    );
    assert_eq!(
        check_pasteboard_data_limits(
            BYTES_PER_MIB + 1,
            Some(BYTES_PER_MIB),
            MAX_IMAGE_BYTES,
            true
        ),
        PasteboardLimitDecision::Skip
    );
    assert_eq!(
        check_pasteboard_data_limits(
            MAX_IMAGE_BYTES,
            Some(MAX_IMAGE_BYTES),
            MAX_IMAGE_BYTES,
            true
        ),
        PasteboardLimitDecision::Accept
    );

    // Hard limit either skips silently (background capture) or errors (strict mode).
    assert_eq!(
        check_pasteboard_data_limits(MAX_IMAGE_BYTES + 1, None, MAX_IMAGE_BYTES, true),
        PasteboardLimitDecision::Skip
    );
    assert_eq!(
        check_pasteboard_data_limits(MAX_IMAGE_BYTES + 1, None, MAX_IMAGE_BYTES, false),
        PasteboardLimitDecision::HardLimitError
    );

    // Verify read_pasteboard_data rejects/skips oversized NSData without needing a byte copy,
    // while keeping the 1-64 MiB image limit contract intact.
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.precopy-limit.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let _: isize = msg_send![board, clearContents];
        let data: Retained<AnyObject> =
            msg_send![class!(NSMutableData), dataWithLength: 2 * BYTES_PER_MIB];
        let raw_ptr: *mut u8 = msg_send![&*data, mutableBytes];
        let png = include_bytes!("../../../icons/icon.png");
        std::ptr::copy_nonoverlapping(png.as_ptr(), raw_ptr, png.len());
        let _: bool = msg_send![board, setData: &*data, forType: ns_string!("public.png")];

        // With a 1 MiB user limit, the 2 MiB image is skipped pre-copy.
        let initial = version(board);
        assert_eq!(
            read_version(board, initial, &|_| false, CaptureSizeLimits::from_mb(4, 1)),
            Ok(None)
        );

        // With a 64 MiB limit (MAX_IMAGE_BYTES), the 2 MiB image is accepted.
        let captured = read_version(
            board,
            initial,
            &|_| false,
            CaptureSizeLimits::from_mb(4, 64),
        )
        .unwrap()
        .map(|(_, payload)| payload);
        assert!(matches!(
            captured,
            Some(ClipboardPayload::Image { bytes, extension })
                if bytes.len() == 2 * BYTES_PER_MIB && extension == "png"
        ));

        let _: () = msg_send![board, releaseGlobally];
    }
}

// Single-strip grayscale TIFF: each PackBits pair expands to 128 zero bytes.
fn packbits_tiff(width: u32, height: u32, depth: u16, frames: u32) -> Vec<u8> {
    let row_bytes = width * u32::from(depth) / 8;
    assert_eq!(row_bytes % 128, 0);
    let strip_bytes = row_bytes / 128 * height * 2;
    let ifd_bytes = 2 + 9 * 12 + 4;
    let strip_offset = 8 + frames * ifd_bytes;
    let mut bytes = b"II\x2a\0\x08\0\0\0".to_vec();
    for frame in 0..frames {
        bytes.extend(9u16.to_le_bytes());
        for (tag, ty, value) in [
            (256u16, 4u16, width),
            (257, 4, height),
            (258, 3, depth.into()),
            (259, 3, 32773),
            (262, 3, 1),
            (273, 4, strip_offset),
            (277, 3, 1),
            (278, 4, height),
            (279, 4, strip_bytes),
        ] {
            bytes.extend(tag.to_le_bytes());
            bytes.extend(ty.to_le_bytes());
            bytes.extend(1u32.to_le_bytes());
            bytes.extend(value.to_le_bytes());
        }
        let next = if frame + 1 < frames {
            8 + (frame + 1) * ifd_bytes
        } else {
            0
        };
        bytes.extend(next.to_le_bytes());
    }
    bytes.extend([129, 0].into_iter().cycle().take(strip_bytes as usize));
    bytes
}

#[test]
fn transcode_tiff_skips_compressed_8k_below_old_pixel_limit() {
    let tiff = packbits_tiff(7680, 4320, 8, 1);
    assert!(tiff.len() < 1024 * 1024);
    let (w, h) = crate::platform::image_dimensions(&tiff).unwrap();
    assert_eq!((w, h), (7680, 4320));
    assert!(u64::from(w) * u64::from(h) < nami::clipboard::MAX_LOCAL_IMAGE_PIXELS);
    assert!(transcode_tiff_to_png(&tiff).is_none());

    let root = std::env::temp_dir().join(format!("nami-tiff-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let mut db = nami::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
    crate::clipboard_runtime::persist_capture(
        &mut db,
        &root,
        ClipboardCapture {
            version: 1,
            source_app: None,
            payload: ClipboardPayload::Image {
                bytes: tiff.clone(),
                extension: "tiff".into(),
            },
        },
    )
    .unwrap();
    let page = db
        .clipboard_page_filtered("", false, Some("image"), None, 1)
        .unwrap();
    assert_eq!(page.total_records, 1);
    let record = db.clipboard_record(&page.records[0].id).unwrap();
    let path = record.image_path.unwrap();
    assert!(path.ends_with(".tiff"));
    let restored = nami::clipboard::read_image(&root, &path).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(restored.as_slice(), tiff.as_slice());
}

#[test]
fn transcode_tiff_byte_budget_is_inclusive_and_fails_closed() {
    // 3072×2048 RGBA8: four 24 MiB buffers leave exactly 32 MiB for the input.
    let input = 32 * 1024 * 1024;
    assert!(tiff_transcode_fits(3072, 2048, 8, input - 1));
    assert!(tiff_transcode_fits(3072, 2048, 8, input));
    assert!(!tiff_transcode_fits(3072, 2048, 8, input + 1));
    assert!(!tiff_transcode_fits(0, 2048, 8, 1));
    assert!(!tiff_transcode_fits(3072, 2048, 0, 1));
    assert!(!tiff_transcode_fits(16, 16, 32, 1));
    assert!(!tiff_transcode_fits(u32::MAX, u32::MAX, 16, 1));
}

#[test]
fn transcode_tiff_uses_frame_depth_and_rejects_multiple_frames_or_bad_headers() {
    assert!(transcode_tiff_to_png(&packbits_tiff(512, 512, 16, 1)).is_some());
    // Identical geometry; only the 16-bit source exceeds the working-byte budget.
    assert!(transcode_tiff_to_png(&packbits_tiff(2560, 2048, 8, 1)).is_some());
    assert!(transcode_tiff_to_png(&packbits_tiff(2560, 2048, 16, 1)).is_none());
    let multipage = packbits_tiff(512, 512, 8, 2);
    let count = with_image_source_from_bytes(&multipage, |source| unsafe {
        assert!(!source.is_null());
        Ok(CGImageSourceGetCount(ImageHandle(source).0))
    })
    .unwrap();
    assert_eq!(count, 2);
    assert!(transcode_tiff_to_png(&multipage).is_none());
    assert!(transcode_tiff_to_png(b"II\x2a\0\xff\xff\xff\xff").is_none());
    assert!(transcode_tiff_to_png(b"not a TIFF").is_none());
}

#[test]
fn transcode_tiff_to_png_shrinks_single_frame_uncompressed_tiff() {
    // Construct a valid 128x128 uncompressed RGBA TIFF (~64 KiB) via AppKit NSBitmapImageRep.
    let tiff_bytes = objc2::rc::autoreleasepool(|_| unsafe {
        let alloc: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
        let bitmap: Option<Retained<AnyObject>> = msg_send![
            alloc,
            initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
            pixelsWide: 128isize,
            pixelsHigh: 128isize,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: ns_string!("NSCalibratedRGBColorSpace"),
            bytesPerRow: 0isize,
            bitsPerPixel: 0isize
        ];
        let bitmap = bitmap.unwrap();
        let tiff: Option<Retained<AnyObject>> = msg_send![&*bitmap, TIFFRepresentation];
        let tiff = tiff.unwrap();
        let len: usize = msg_send![&*tiff, length];
        let ptr: *const u8 = msg_send![&*tiff, bytes];
        std::slice::from_raw_parts(ptr, len).to_vec()
    });
    assert!(tiff_bytes.len() > 60_000);
    let png = transcode_tiff_to_png(&tiff_bytes).expect("single-frame TIFF should transcode");
    assert!(png_bytes(&png));
    assert!(png.len() < tiff_bytes.len() / 10);
    assert_eq!(crate::platform::image_dimensions(&png).unwrap(), (128, 128));
}

#[test]
fn thumbnail_decoders_reject_images_exceeding_64mp_limit() {
    use flate2::{write::ZlibEncoder, Compression, Crc};
    use std::io::Write;

    fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + data.len());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc = Crc::new();
        crc.update(kind);
        crc.update(data);
        out.extend_from_slice(&crc.sum().to_be_bytes());
        out
    }

    // Build a valid tiny 10000x10000 (100 MP > 64 MP) 1-bit grayscale PNG.
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&10_000u32.to_be_bytes());
    ihdr.extend_from_slice(&10_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[1, 0, 0, 0, 0]);
    let row = vec![0u8; 1 + 10_000 / 8];
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    for _ in 0..10_000 {
        encoder.write_all(&row).unwrap();
    }
    let idat = encoder.finish().unwrap();

    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
    png.extend_from_slice(&png_chunk(b"IDAT", &idat));
    png.extend_from_slice(&png_chunk(b"IEND", &[]));
    assert!(png.len() < LIMIT);

    let dir = std::env::temp_dir().join(format!(
        "nami-64mp-decoder-test-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("huge.png");
    std::fs::write(&path, &png).unwrap();

    assert_eq!(
        clipboard_image_preview(&png, 256).unwrap_err(),
        "clipboard_image_limit"
    );
    assert_eq!(
        clipboard_image_preview_from_path(&path, 256).unwrap_err(),
        "clipboard_image_limit"
    );
    assert_eq!(
        clipboard_image_preview_encoded_from_path(&path, 256).unwrap_err(),
        "clipboard_image_limit"
    );
    assert_eq!(
        clipboard_square_icon_thumb_from_path(&path, 44, true).unwrap_err(),
        "clipboard_image_limit"
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn office_text_preference_bundle_and_meaningful_text_helpers() {
    for bundle in [
        "com.microsoft.excel",
        "COM.MICROSOFT.EXCEL",
        "com.microsoft.powerpoint",
        "com.microsoft.word",
        "com.apple.iwork.numbers",
        "Com.Apple.iWork.Numbers",
        "com.apple.iwork.keynote",
        "com.apple.iwork.pages",
        "com.kingsoft.wpsoffice.mac",
        "com.kingsoft.wpsoffice.mac.global",
        "org.libreoffice.script",
    ] {
        assert!(prefers_text_over_image_bundle(Some(bundle)), "{bundle}");
    }
    for other in [
        None,
        Some(""),
        Some("com.google.Chrome"),
        Some("com.apple.Safari"),
        Some("com.tencent.xinWeChat"),
        Some("com.figma.Desktop"),
        Some("com.apple.Preview"),
    ] {
        assert!(!prefers_text_over_image_bundle(other), "{other:?}");
    }

    for empty in [
        "",
        "   \n\t\r  ",
        "\u{FFFC}",
        " \u{FFFC}\n\t",
        "\u{200B}\u{FEFF}\u{2060}",
    ] {
        assert!(!has_meaningful_plain_text(empty), "{empty:?}");
    }
    for meaningful in ["A1", "0", "\u{FFFC}Cell A1", "https://example.com"] {
        assert!(has_meaningful_plain_text(meaningful), "{meaningful:?}");
    }
}

#[test]
fn office_text_preference_read_version_matrix() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.test.office-priority.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let png_bytes = include_bytes!("../../../icons/icon.png");
        let tiff_bytes = packbits_tiff(128, 64, 8, 1);
        let html_bytes = b"<table><tr><td>A1</td><td>B1</td></tr></table>";

        let write_item = |configure: &dyn Fn(&AnyObject)| {
            let _: isize = msg_send![board, clearContents];
            let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
            configure(&item);
            let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
            let _: bool = msg_send![board, writeObjects: &*items];
        };

        // 1. Office: TIFF + plain text + HTML -> prefers RichText over TIFF.
        write_item(&|item| {
            let tiff_data = objc2_foundation::NSData::with_bytes(&tiff_bytes);
            let html_data = objc2_foundation::NSData::with_bytes(html_bytes);
            let _: bool = msg_send![item, setData: &*tiff_data, forType: ns_string!("public.tiff")];
            let _: bool = msg_send![item, setData: &*html_data, forType: ns_string!("public.html")];
            let _: bool = msg_send![
                item,
                setString: ns_string!("A1\tB1"),
                forType: ns_string!("public.utf8-plain-text")
            ];
        });
        let initial = version(board);
        assert_eq!(
            read_version_with_options(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict(),
                true,
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::RichText {
                text: "A1\tB1".into(),
                formatting: ClipboardTextFormatting {
                    html: Some(html_bytes.to_vec()),
                    rtf: None,
                },
            })
        );

        // 2. Non-Office: exact same TIFF + plain text + HTML -> keeps Image.
        assert!(matches!(
            read_version_with_options(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict(),
                false,
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::Image { extension, .. }) if extension == "tiff"
        ));

        // 3. Office: PNG + link text -> preserves Text so link classifier handles it.
        write_item(&|item| {
            let png_data = objc2_foundation::NSData::with_bytes(png_bytes);
            let _: bool = msg_send![item, setData: &*png_data, forType: ns_string!("public.png")];
            let _: bool = msg_send![
                item,
                setString: ns_string!("https://example.com/sheet"),
                forType: ns_string!("public.utf8-plain-text")
            ];
        });
        let initial = version(board);
        assert_eq!(
            read_version_with_options(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict(),
                true,
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::Text("https://example.com/sheet".into()))
        );

        // 4. Office: pure TIFF image (no plain text) -> captures Image.
        write_item(&|item| {
            let tiff_data = objc2_foundation::NSData::with_bytes(&tiff_bytes);
            let _: bool = msg_send![item, setData: &*tiff_data, forType: ns_string!("public.tiff")];
        });
        let initial = version(board);
        assert!(matches!(
            read_version_with_options(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict(),
                true,
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::Image { extension, .. }) if extension == "tiff"
        ));

        // 5. Office: TIFF + HTML only (no plain text) -> captures Image.
        write_item(&|item| {
            let tiff_data = objc2_foundation::NSData::with_bytes(&tiff_bytes);
            let html_data = objc2_foundation::NSData::with_bytes(html_bytes);
            let _: bool = msg_send![item, setData: &*tiff_data, forType: ns_string!("public.tiff")];
            let _: bool = msg_send![item, setData: &*html_data, forType: ns_string!("public.html")];
        });
        let initial = version(board);
        assert!(matches!(
            read_version_with_options(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict(),
                true,
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::Image { extension, .. }) if extension == "tiff"
        ));

        // 6. Office: TIFF + U+FFFC object-replacement placeholder -> captures Image.
        write_item(&|item| {
            let tiff_data = objc2_foundation::NSData::with_bytes(&tiff_bytes);
            let _: bool = msg_send![item, setData: &*tiff_data, forType: ns_string!("public.tiff")];
            let _: bool = msg_send![
                item,
                setString: ns_string!("\u{FFFC}"),
                forType: ns_string!("public.utf8-plain-text")
            ];
        });
        let initial = version(board);
        assert!(matches!(
            read_version_with_options(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict(),
                true,
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::Image { extension, .. }) if extension == "tiff"
        ));

        // 7. Office: public.file-url + TIFF + plain text -> Files still wins.
        let tmp_dir = std::env::temp_dir()
            .to_string_lossy()
            .trim_end_matches('/')
            .to_owned();
        let file_url = format!("file://{tmp_dir}");
        let file_url_ns = NSString::from_str(&file_url);
        write_item(&|item| {
            let tiff_data = objc2_foundation::NSData::with_bytes(&tiff_bytes);
            let _: bool =
                msg_send![item, setString: &*file_url_ns, forType: ns_string!("public.file-url")];
            let _: bool = msg_send![item, setData: &*tiff_data, forType: ns_string!("public.tiff")];
            let _: bool = msg_send![
                item,
                setString: ns_string!("fallback.txt"),
                forType: ns_string!("public.utf8-plain-text")
            ];
        });
        let initial = version(board);
        assert!(matches!(
            read_version_with_options(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict(),
                true,
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::Files(_))
        ));

        // 8. Office: oversized plain text + TIFF -> returns Ok(None) without falling back to TIFF.
        write_item(&|item| {
            let tiff_data = objc2_foundation::NSData::with_bytes(&tiff_bytes);
            let _: bool = msg_send![item, setData: &*tiff_data, forType: ns_string!("public.tiff")];
            let _: bool = msg_send![
                item,
                setString: ns_string!("this text exceeds the custom limit"),
                forType: ns_string!("public.utf8-plain-text")
            ];
        });
        let initial = version(board);
        let tiny_text_limit = CaptureSizeLimits {
            max_text_bytes: Some(8),
            max_image_bytes: None,
            skip_over_hard_limit: true,
        };
        assert_eq!(
            read_version_with_options(board, initial, &|_| false, tiny_text_limit, true),
            Ok(None)
        );

        let _: () = msg_send![board, releaseGlobally];
    }
}

#[test]
fn malformed_file_url_and_corrupt_image_fall_back_and_legacy_filenames_and_webp_gif_capture() {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.capture-hardening.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];

        // 1. Malformed / non-file public.file-url skips cleanly and falls back to plain text.
        let _: isize = msg_send![board, clearContents];
        let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![
            &*item,
            setString: ns_string!("https://not-a-file.example.com"),
            forType: ns_string!("public.file-url")
        ];
        let _: bool = msg_send![
            &*item,
            setString: ns_string!("recovered plain text"),
            forType: ns_string!("public.utf8-plain-text")
        ];
        let array: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
        let _: bool = msg_send![board, writeObjects: &*array];
        let initial = version(board);
        assert_eq!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict()
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::Text("recovered plain text".into()))
        );

        // 2. Corrupt non-PNG bytes under public.png do not preempt accompanying plain text.
        let _: isize = msg_send![board, clearContents];
        let corrupt = objc2_foundation::NSData::with_bytes(b"not actually a png");
        let _: bool = msg_send![board, setData: &*corrupt, forType: ns_string!("public.png")];
        let _: bool = msg_send![
            board,
            setString: ns_string!("text survives corrupt png"),
            forType: ns_string!("public.utf8-plain-text")
        ];
        let initial = version(board);
        assert_eq!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict()
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::Text("text survives corrupt png".into()))
        );

        // 3. Explicit WebP and GIF containers can be captured without decoding pixels.
        let _: isize = msg_send![board, clearContents];
        let webp = objc2_foundation::NSData::with_bytes(b"RIFF\x12\0\0\0WEBPVP8 \x06\0\0\0sample");
        let _: bool =
            msg_send![board, setData: &*webp, forType: ns_string!("org.webmproject.webp")];
        let initial = version(board);
        assert!(matches!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict()
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::Image { extension, .. }) if extension == "webp"
        ));

        let _: isize = msg_send![board, clearContents];
        let gif = objc2_foundation::NSData::with_bytes(b"GIF89a\x01\0\x01\0synthetic\x3b");
        let _: bool = msg_send![board, setData: &*gif, forType: ns_string!("com.compuserve.gif")];
        let initial = version(board);
        assert!(matches!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict()
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::Image { extension, .. }) if extension == "gif"
        ));

        // 4. Legacy NSFilenamesPboardType captures valid absolute paths and ignores relative ones.
        let _: isize = msg_send![board, clearContents];
        let tmp_dir = std::env::temp_dir()
            .to_string_lossy()
            .trim_end_matches('/')
            .to_owned();
        let valid_ns = NSString::from_str(&tmp_dir);
        let rel_ns = NSString::from_str("relative/ignored.txt");
        let objs: [*const AnyObject; 2] = [
            Retained::as_ptr(&valid_ns).cast(),
            Retained::as_ptr(&rel_ns).cast(),
        ];
        let paths_array: Retained<AnyObject> =
            msg_send![class!(NSArray), arrayWithObjects: objs.as_ptr(), count: 2usize];
        let types_array: Retained<AnyObject> = msg_send![
            class!(NSArray),
            arrayWithObject: ns_string!("NSFilenamesPboardType")
        ];
        let _: isize =
            msg_send![board, declareTypes: &*types_array, owner: std::ptr::null::<AnyObject>()];
        let _: bool = msg_send![
            board,
            setPropertyList: &*paths_array,
            forType: ns_string!("NSFilenamesPboardType")
        ];
        let initial = version(board);
        assert_eq!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict()
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::Files(vec![tmp_dir]))
        );

        // 5. Zero-width-only plain text is skipped (not stored as blank text) and falls back
        //    to accompanying public.html or public.url when present.
        let _: isize = msg_send![board, clearContents];
        let _: bool = msg_send![
            board,
            setString: ns_string!(" \u{200B}\u{FEFF}\u{2060} "),
            forType: ns_string!("public.utf8-plain-text")
        ];
        let initial = version(board);
        assert_eq!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict()
            )
            .unwrap(),
            None
        );

        let _: isize = msg_send![board, clearContents];
        let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![
            &*item,
            setString: ns_string!("\u{200B}\u{FEFF}"),
            forType: ns_string!("public.utf8-plain-text")
        ];
        let _: bool = msg_send![
            &*item,
            setString: ns_string!("https://example.com/from-url-fallback"),
            forType: ns_string!("public.url")
        ];
        let array: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
        let _: bool = msg_send![board, writeObjects: &*array];
        let initial = version(board);
        assert_eq!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict()
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::Text(
                "https://example.com/from-url-fallback".into()
            ))
        );

        let _: isize = msg_send![board, clearContents];
        let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        let _: bool = msg_send![
            &*item,
            setString: ns_string!("\u{200B}"),
            forType: ns_string!("public.utf8-plain-text")
        ];
        let html = objc2_foundation::NSData::with_bytes(b"<p>Recovered from HTML</p>");
        let _: bool = msg_send![&*item, setData: &*html, forType: ns_string!("public.html")];
        let array: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
        let _: bool = msg_send![board, writeObjects: &*array];
        let initial = version(board);
        assert!(matches!(
            read_version(
                board,
                initial,
                &|_| false,
                CaptureSizeLimits::unbounded_strict()
            )
            .unwrap()
            .map(|(_, p)| p),
            Some(ClipboardPayload::RichText { text, .. }) if text == "Recovered from HTML"
        ));

        let _: () = msg_send![board, releaseGlobally];
    }
}

#[test]
fn rgba_to_nv12_bt709_full_range_matches_expected_luma_and_chroma() {
    let rgba: [u8; 16] = [
        0, 0, 0, 255, // black
        255, 255, 255, 255, // white
        128, 128, 128, 255, // gray
        255, 0, 0, 255, // red
    ];
    let mut y = [0u8; 4];
    let mut uv = [0u8; 2];
    rgba_to_nv12_bt709_full_range(&rgba, 2, 2, &mut y, 2, &mut uv, 2);
    assert_eq!(y[0], 0);
    assert_eq!(y[1], 255);
    assert!(y[2].abs_diff(128) <= 1);
    assert!(y[3].abs_diff(54) <= 1);
    // Average of (0,255,128,255)=160, (0,255,128,0)=96, (0,255,128,0)=96 -> red-leaning chroma (Cr > 128).
    assert!(uv[1] > 140, "expected red-leaning Cr > 140, got {}", uv[1]);
    assert!(uv[0] < 128, "expected Cb < 128, got {}", uv[0]);

    let blue_rgba = [0u8, 0, 255, 255].repeat(4);
    rgba_to_nv12_bt709_full_range(&blue_rgba, 2, 2, &mut y, 2, &mut uv, 2);
    assert!(uv[0] > 240, "expected pure blue Cb > 240, got {}", uv[0]);
    assert!(uv[1] < 120, "expected pure blue Cr < 120, got {}", uv[1]);
}

#[test]
fn wallpaper_iosurface_420f_allocates_under_1_35_mb_and_releases_cleanly() {
    let dir = std::env::temp_dir().join(format!("nami-wallpaper-420f-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sample.jpg");
    let mut pixels = vec![0x40u8; 64 * 64 * 4];
    for px in pixels.as_chunks_mut::<4>().0 {
        *px = [0x33, 0x66, 0xCC, 0xFF];
    }
    let jpeg = unsafe { encode_rgba_as_jpeg(&mut pixels, 64, 64, 0.84).unwrap() };
    std::fs::write(&path, jpeg).unwrap();

    let surface = decode_wallpaper_iosurface(&path, 1120, 760)
        .expect("expected 420f IOSurface for valid JPEG");
    let alloc_bytes = unsafe { IOSurfaceGetAllocSize(surface) };
    assert!(
        alloc_bytes > 0 && alloc_bytes <= 1_400_000,
        "unexpected 420f IOSurface allocation: {alloc_bytes} bytes"
    );
    unsafe { CFRelease(surface) };
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn wallpaper_crop_matches_top_left_origin_quadrants() {
    let dir = std::env::temp_dir().join(format!("nami-wallpaper-crop-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("quadrants.jpg");

    let w = 224usize;
    let h = 152usize;
    let mut pixels = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let top = y < h / 2;
            let left = x < w / 2;
            let rgb = match (top, left) {
                (true, true) => [230u8, 30, 30, 255],  // top-left: red
                (true, false) => [30, 220, 30, 255],   // top-right: green
                (false, true) => [30, 60, 230, 255],   // bottom-left: blue
                (false, false) => [235, 220, 30, 255], // bottom-right: yellow
            };
            let idx = (y * w + x) * 4;
            pixels[idx..idx + 4].copy_from_slice(&rgb);
        }
    }
    let jpeg = unsafe { encode_rgba_as_jpeg(&mut pixels, w, h, 0.96).unwrap() };
    std::fs::write(&path, jpeg).unwrap();

    let preview = decode_wallpaper_preview(&path, 1120, 0.85).expect("preview decode failed");
    assert_eq!((preview.width, preview.height), (224, 152));

    let center_rgb = |jpeg_bytes: &[u8]| -> (u8, u8, u8) {
        with_image_source_from_bytes(jpeg_bytes, |source| unsafe {
            let img = create_thumbnail_cg_image_at_index(source, 0, 512).unwrap();
            let iw = CGImageGetWidth(img.0);
            let ih = CGImageGetHeight(img.0);
            let mut buf = vec![0u8; iw * ih * 4];
            let space = create_wallpaper_color_space().unwrap();
            let ctx = create_rgba_bitmap_context(&mut buf, iw, ih, space.0).unwrap();
            let rect = objc2_foundation::NSRect::new(
                objc2_foundation::NSPoint::new(0.0, 0.0),
                objc2_foundation::NSSize::new(iw as f64, ih as f64),
            );
            CGContextDrawImage(ctx.0.cast_mut(), rect, img.0);
            let idx = ((ih / 2) * iw + (iw / 2)) * 4;
            Ok((buf[idx], buf[idx + 1], buf[idx + 2]))
        })
        .unwrap()
    };

    let cases = [
        ((0.0, 0.0, 0.5, 0.5), "red"),
        ((0.5, 0.0, 0.5, 0.5), "green"),
        ((0.0, 0.5, 0.5, 0.5), "blue"),
        ((0.5, 0.5, 0.5, 0.5), "yellow"),
    ];
    for ((cx, cy, cw, ch), label) in cases {
        let pair =
            decode_wallpaper_pair(&path, cx, cy, cw, ch, 112, 76, 48, 30, 0.92, 0.92).unwrap();
        for (kind, bytes) in [("full", &pair.full_jpeg), ("thumb", &pair.thumb_jpeg)] {
            let (r, g, b) = center_rgb(bytes);
            let ok = match label {
                "red" => r > 180 && g < 80 && b < 80,
                "green" => g > 180 && r < 80 && b < 80,
                "blue" => b > 180 && r < 80 && g < 110,
                "yellow" => r > 180 && g > 180 && b < 80,
                _ => false,
            };
            assert!(ok, "{kind} quadrant {label} got rgb=({r},{g},{b})");
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}
