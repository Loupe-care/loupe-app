use tokio::net::TcpListener;
use tokio::sync::mpsc;

use loupe_client_core::device::protocol::{
    BurstHeader, CmdAuthSign, CmdCaptureBurst, CmdHello, DeviceConfig, DeviceTelemetry, EvtStatus,
    PacketHeader, PacketType, RspAuthSign, RspBurstAck, RspHelloAck, BURST_HEADER_LEN,
    CFG_MASK_LIGHT_MODE, CFG_MASK_PREVIEW_FPS, LOUPE_PROTO_VERSION, PKT_FLAG_CRC32,
    PKT_FLAG_RAW_CFA, PKT_HEADER_LEN, WIRE_XPORT_WIFI,
};
use loupe_client_core::device::{DeviceSession, PreviewFrame, TransportKind};

#[test]
fn lup2_and_lpb1_roundtrip() {
    let cfg = DeviceConfig {
        mask: CFG_MASK_LIGHT_MODE | CFG_MASK_PREVIEW_FPS,
        preview_enabled: 1,
        light_mode: 2,
        preview_fps: 15,
        jpeg_quality: 80,
        exposure_us: 10_000,
        gain_x100: 150,
        preview_res: 0,
        reserved: 0,
    };
    assert_eq!(DeviceConfig::decode(&cfg.encode()).unwrap(), cfg);

    let hello = CmdHello::current_os();
    assert_eq!(hello.proto_ver, LOUPE_PROTO_VERSION);
    assert_eq!(CmdHello::decode(&hello.encode()).unwrap(), hello);

    let ack = RspHelloAck {
        proto_ver: LOUPE_PROTO_VERSION,
        active_transport: WIRE_XPORT_WIFI,
        burst_frames: 12,
        preview_w: 272,
        preview_h: 336,
        cam_w: 1124,
        cam_h: 1364,
        fw_ver: "0.1.0".into(),
        serial: "LOUPE-DK-0001".into(),
    };
    assert_eq!(RspHelloAck::decode(&ack.encode()).unwrap(), ack);

    let tel = DeviceTelemetry {
        temp_led_c: 31.5,
        temp_sensor_c: 30.2,
        tof_distance_mm: 38.0,
        hydration_pf: 12.4,
        battery_mv: 4020,
        charging: true,
        skin_seal: true,
        transport: WIRE_XPORT_WIFI,
        device_state: 2,
    };
    assert_eq!(DeviceTelemetry::decode(&tel.encode()).unwrap(), tel);

    let payload = b"123456789";
    let bh = BurstHeader {
        burst_id: 7,
        num_frames: 12,
        width: 1124,
        height: 1364,
        bpp_code: 10,
        payload_sz: payload.len() as u32,
        led_temp_c: 29.0,
        tof_mm: 37.5,
        crc32: crc32fast::hash(payload),
    };
    let decoded_bh = BurstHeader::decode(&bh.encode()).unwrap();
    assert_eq!(decoded_bh, bh);
    assert!(decoded_bh.verify_crc(payload));
    assert!(!decoded_bh.verify_crc(b"123456780"));

    let evt = EvtStatus {
        device_state: 4,
        active_transport: 2,
        fault_flags: 0,
        reason: 2,
    };
    assert_eq!(EvtStatus::decode(&evt.encode()).unwrap(), evt);

    let burst_ack = RspBurstAck {
        burst_id: 7,
        status: 0,
    };
    assert_eq!(RspBurstAck::decode(&burst_ack.encode()).unwrap(), burst_ack);

    let cap = CmdCaptureBurst {
        require_skin_seal: false,
        recipe_mask: 0,
    };
    assert_eq!(CmdCaptureBurst::decode(&cap.encode()).unwrap(), cap);

    let raw_cfa_hdr = PacketHeader::with_flags(
        PacketType::DataPreviewMjpeg,
        PKT_FLAG_RAW_CFA,
        42,
        b"\xFF\xD8\xFF\xD9",
        true,
    );
    assert!(raw_cfa_hdr.is_raw_cfa());
    assert_ne!(raw_cfa_hdr.flags & PKT_FLAG_CRC32, 0);
    let decoded_hdr = PacketHeader::decode(&raw_cfa_hdr.encode()).unwrap();
    assert_eq!(decoded_hdr, raw_cfa_hdr);
    assert!(decoded_hdr.is_raw_cfa());
    decoded_hdr
        .verify_payload_crc(b"\xFF\xD8\xFF\xD9")
        .unwrap();

    let pf = PreviewFrame::new(42, PKT_FLAG_RAW_CFA, vec![0xFF, 0xD8, 0xFF, 0xD9]);
    assert!(pf.is_raw_cfa());
    assert!(!PreviewFrame::new(43, 0, vec![]).is_raw_cfa());

    let auth_cmd = CmdAuthSign { nonce: [0xAB; 32] };
    assert_eq!(CmdAuthSign::decode(&auth_cmd.encode()).unwrap(), auth_cmd);
    assert!(CmdAuthSign::decode(&[0u8; 31]).is_err());

    let auth_rsp = RspAuthSign {
        counter: 42,
        sig: vec![0xCD; 64],
        device_cert_json: r#"{"serial":"LOUPE-TEST-0001","version":1}"#.into(),
    };
    let encoded_rsp = auth_rsp.encode().unwrap();
    assert_eq!(RspAuthSign::decode(&encoded_rsp).unwrap(), auth_rsp);
    assert_eq!(
        PacketType::from_u8(PacketType::CmdAuthSign as u8).unwrap(),
        PacketType::CmdAuthSign
    );
    assert_eq!(
        PacketType::from_u8(PacketType::RspAuthSign as u8).unwrap(),
        PacketType::RspAuthSign
    );
}

#[tokio::test]
async fn wifi_loopback_session_flow() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();

    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();

        // 1. Receive CMD_HELLO
        let mut hdr_buf = [0u8; PKT_HEADER_LEN];
        sock.read_exact(&mut hdr_buf).await.unwrap();
        let hdr = PacketHeader::decode(&hdr_buf).unwrap();
        assert_eq!(hdr.pkt_type, PacketType::CmdHello);
        let mut pay = vec![0u8; hdr.payload_len as usize];
        sock.read_exact(&mut pay).await.unwrap();
        hdr.verify_payload_crc(&pay).unwrap();

        // Send RSP_HELLO_ACK
        let ack = RspHelloAck {
            proto_ver: LOUPE_PROTO_VERSION,
            active_transport: WIRE_XPORT_WIFI,
            burst_frames: 12,
            preview_w: 272,
            preview_h: 336,
            cam_w: 1124,
            cam_h: 1364,
            fw_ver: "0.1.0".into(),
            serial: "LOUPE-TEST".into(),
        }
        .encode();
        let ack_hdr = PacketHeader::new(PacketType::RspHelloAck, hdr.seq, &ack, true);
        sock.write_all(&ack_hdr.encode()).await.unwrap();
        sock.write_all(&ack).await.unwrap();

        // 2. Push one standard preview MJPEG packet and one Strategy B raw-CFA packet
        let jpeg = vec![0xFFu8, 0xD8, 0x01, 0x02, 0xFF, 0xD9];
        let p_hdr = PacketHeader::new(PacketType::DataPreviewMjpeg, 10, &jpeg, false);
        sock.write_all(&p_hdr.encode()).await.unwrap();
        sock.write_all(&jpeg).await.unwrap();

        let raw_cfa_jpeg = vec![0xFFu8, 0xD8, 0x03, 0x04, 0xFF, 0xD9];
        let raw_hdr = PacketHeader::with_flags(
            PacketType::DataPreviewMjpeg,
            PKT_FLAG_RAW_CFA,
            11,
            &raw_cfa_jpeg,
            false,
        );
        sock.write_all(&raw_hdr.encode()).await.unwrap();
        sock.write_all(&raw_cfa_jpeg).await.unwrap();

        // 3. Read CMD_SET_CONFIG (skip any CMD_PING)
        loop {
            sock.read_exact(&mut hdr_buf).await.unwrap();
            let h = PacketHeader::decode(&hdr_buf).unwrap();
            let mut p = vec![0u8; h.payload_len as usize];
            if !p.is_empty() {
                sock.read_exact(&mut p).await.unwrap();
            }
            if h.pkt_type == PacketType::CmdSetConfig {
                let rh = PacketHeader::new(PacketType::RspConfig, h.seq, &p, true);
                sock.write_all(&rh.encode()).await.unwrap();
                sock.write_all(&p).await.unwrap();
                break;
            }
        }

        // 4. Read CMD_CAPTURE_BURST and reply with DATA_BURST_DUMP
        loop {
            sock.read_exact(&mut hdr_buf).await.unwrap();
            let h = PacketHeader::decode(&hdr_buf).unwrap();
            let mut p = vec![0u8; h.payload_len as usize];
            if !p.is_empty() {
                sock.read_exact(&mut p).await.unwrap();
            }
            if h.pkt_type == PacketType::CmdCaptureBurst {
                let burst_payload = vec![0xABu8; 4096];
                let bh = BurstHeader {
                    burst_id: 1,
                    num_frames: 12,
                    width: 1124,
                    height: 1364,
                    bpp_code: 10,
                    payload_sz: burst_payload.len() as u32,
                    led_temp_c: 30.0,
                    tof_mm: 35.0,
                    crc32: crc32fast::hash(&burst_payload),
                };
                let mut full = Vec::with_capacity(BURST_HEADER_LEN + burst_payload.len());
                full.extend_from_slice(&bh.encode());
                full.extend_from_slice(&burst_payload);
                let dh = PacketHeader::new(PacketType::DataBurstDump, 20, &full, false);
                sock.write_all(&dh.encode()).await.unwrap();
                sock.write_all(&full).await.unwrap();
                break;
            }
        }

        // 5. Read RSP_BURST_ACK (skip any CMD_PING)
        loop {
            sock.read_exact(&mut hdr_buf).await.unwrap();
            let ack_h = PacketHeader::decode(&hdr_buf).unwrap();
            let mut ack_p = vec![0u8; ack_h.payload_len as usize];
            if !ack_p.is_empty() {
                sock.read_exact(&mut ack_p).await.unwrap();
            }
            if ack_h.pkt_type == PacketType::RspBurstAck {
                assert_eq!(RspBurstAck::decode(&ack_p).unwrap().status, 0);
                break;
            }
        }
    });

    let (prev_tx, mut prev_rx) = mpsc::channel(8);
    let (evt_tx, _evt_rx) = mpsc::channel(16);
    let session = DeviceSession::connect_wifi(&addr, prev_tx, evt_tx)
        .await
        .unwrap();
    assert_eq!(session.transport_kind(), TransportKind::Wifi);
    assert_eq!(session.info().serial, "LOUPE-TEST");

    let frame = prev_rx.recv().await.unwrap();
    assert_eq!(frame.seq, 10);
    assert!(!frame.is_raw_cfa());
    assert_eq!(&frame.jpeg[..2], &[0xFF, 0xD8]);

    let raw_frame = prev_rx.recv().await.unwrap();
    assert_eq!(raw_frame.seq, 11);
    assert!(raw_frame.is_raw_cfa());
    assert_eq!(raw_frame.jpeg, vec![0xFF, 0xD8, 0x03, 0x04, 0xFF, 0xD9]);

    let cfg = DeviceConfig {
        mask: CFG_MASK_LIGHT_MODE,
        light_mode: 1,
        ..Default::default()
    };
    let applied = session.set_config(cfg).await.unwrap();
    assert_eq!(applied.light_mode, 1);

    let dump = session.capture_burst(false).await.unwrap();
    assert!(dump.crc_ok);
    assert_eq!(dump.header.num_frames, 12);
    assert_eq!(dump.payload.len(), 4096);

    session.disconnect().await;
    server.await.unwrap();
}

#[tokio::test]
async fn handshake_resyncs_past_stale_bytes() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();

    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();

        // Simulate stale mid-JPEG bytes + a stale preview packet preceding RSP_HELLO_ACK
        let stale_tail = vec![0xFFu8, 0xD8, 0xAA, 0xBB, 0x4C, 0x55, 0x00, 0xFF, 0xD9];
        sock.write_all(&stale_tail).await.unwrap();
        let stale_jpeg = vec![0xFFu8, 0xD8, 0x10, 0x20, 0xFF, 0xD9];
        let stale_hdr = PacketHeader::new(PacketType::DataPreviewMjpeg, 99, &stale_jpeg, false);
        sock.write_all(&stale_hdr.encode()).await.unwrap();
        sock.write_all(&stale_jpeg).await.unwrap();

        let mut hdr_buf = [0u8; PKT_HEADER_LEN];
        sock.read_exact(&mut hdr_buf).await.unwrap();
        let hdr = PacketHeader::decode(&hdr_buf).unwrap();
        assert_eq!(hdr.pkt_type, PacketType::CmdHello);
        let mut pay = vec![0u8; hdr.payload_len as usize];
        sock.read_exact(&mut pay).await.unwrap();

        let ack = RspHelloAck {
            proto_ver: LOUPE_PROTO_VERSION,
            active_transport: WIRE_XPORT_WIFI,
            burst_frames: 12,
            preview_w: 272,
            preview_h: 336,
            cam_w: 1124,
            cam_h: 1364,
            fw_ver: "0.1.0".into(),
            serial: "LOUPE-RESYNC".into(),
        }
        .encode();
        let ack_hdr = PacketHeader::new(PacketType::RspHelloAck, hdr.seq, &ack, true);
        sock.write_all(&ack_hdr.encode()).await.unwrap();
        sock.write_all(&ack).await.unwrap();

        // Wait for clean CMD_BYE on disconnect
        let _ = sock.read_exact(&mut hdr_buf).await;
    });

    let (prev_tx, _prev_rx) = mpsc::channel(8);
    let (evt_tx, _evt_rx) = mpsc::channel(16);
    let session = DeviceSession::connect_wifi(&addr, prev_tx, evt_tx)
        .await
        .expect("handshake should resync past stale bytes");
    assert_eq!(session.info().serial, "LOUPE-RESYNC");

    session.disconnect().await;
    server.await.unwrap();
}

#[tokio::test]
#[ignore = "requires a connected STM32N6570-DK running dk-release over USB-C"]
async fn live_dk_auth_sign_v1() {
    use loupe_client_core::crypto::{
        parse_p256_pubkey_b64, verify_auth_challenge_signature, DeviceCert,
    };

    let (prev_tx, _prev_rx) = mpsc::channel(32);
    let (evt_tx, _evt_rx) = mpsc::channel(32);
    let session = DeviceSession::connect_usb(prev_tx, evt_tx)
        .await
        .expect("connect_usb to STM32N6570-DK");

    println!(
        "Connected: serial={} fw={} proto={} xport={:?}",
        session.info().serial,
        session.info().fw_ver,
        session.info().proto_ver,
        session.transport_kind()
    );

    let nonce_1: [u8; 32] = core::array::from_fn(|i| 0x11u8.wrapping_add(i as u8));
    let rsp1 = session
        .sign_auth_challenge(nonce_1)
        .await
        .expect("sign_auth_challenge #1");
    println!("RSP1 counter={} sig_len={} cert={}", rsp1.counter, rsp1.sig.len(), rsp1.device_cert_json);
    assert_eq!(rsp1.sig.len(), 64);

    let cert1: DeviceCert =
        serde_json::from_str(&rsp1.device_cert_json).expect("parse device_cert_json #1");
    assert_eq!(cert1.pubkey_alg, "ES256");
    assert_eq!(cert1.mcu_uid_sha256.len(), 64);
    let pubkey1 = parse_p256_pubkey_b64(&cert1.pubkey_b64).expect("parse P-256 pubkey #1");
    verify_auth_challenge_signature(&pubkey1, &nonce_1, rsp1.counter, &rsp1.sig)
        .expect("verify LOUPE_AUTH_V1 signature #1");

    let nonce_2: [u8; 32] = core::array::from_fn(|i| 0xA5u8.wrapping_add((i * 3) as u8));
    let rsp2 = session
        .sign_auth_challenge(nonce_2)
        .await
        .expect("sign_auth_challenge #2");
    println!("RSP2 counter={} sig_len={}", rsp2.counter, rsp2.sig.len());
    assert_eq!(rsp2.counter, rsp1.counter + 1);
    assert_ne!(rsp2.sig, rsp1.sig);

    let cert2: DeviceCert =
        serde_json::from_str(&rsp2.device_cert_json).expect("parse device_cert_json #2");
    assert_eq!(cert2.pubkey_b64, cert1.pubkey_b64);
    verify_auth_challenge_signature(&pubkey1, &nonce_2, rsp2.counter, &rsp2.sig)
        .expect("verify LOUPE_AUTH_V1 signature #2");

    session.disconnect().await;
    println!("LIVE LOUPE_AUTH_V1 PASS!");
}
