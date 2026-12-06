use hd60::fake::{Call, FakeCard};
use hd60::protocol::{EP_FW_OUT, FW_GO, REQ_I2C_R, REQ_I2C_W, REQ_ID, REQ_ID_VALUE, REQ_STATUS};
use hd60::transport::{Transport, UsbError};

#[test]
fn id_stalls_until_go() {
    let mut c = FakeCard::new();
    assert!(matches!(
        c.control_in(REQ_ID, REQ_ID_VALUE, 0, 4),
        Err(UsbError::Stall)
    ));
    c.bulk_out(EP_FW_OUT, &[0x00, 0x00, 0x00, 0x01, 0xff])
        .unwrap();
    assert!(matches!(
        c.control_in(REQ_ID, REQ_ID_VALUE, 0, 4),
        Err(UsbError::Stall)
    ));
    c.bulk_out(EP_FW_OUT, &FW_GO).unwrap();
    assert_eq!(
        c.control_in(REQ_ID, REQ_ID_VALUE, 0, 4).unwrap(),
        [0xd9, 0x0f, 0x5c, 0x00]
    );
    assert!(c.booted);
}

#[test]
fn status_ready() {
    let mut c = FakeCard::new();
    assert_eq!(c.control_in(REQ_STATUS, 0, 0, 2).unwrap(), [0x00, 0x01]);
}

#[test]
fn injected_failure_at_call() {
    let mut c = FakeCard::new();
    c.fail_at_call = Some(1);
    assert!(c.control_in(REQ_STATUS, 0, 0, 2).is_ok());
    assert!(matches!(
        c.control_in(REQ_STATUS, 0, 0, 2),
        Err(UsbError::Io(_))
    ));
    assert!(c.control_in(REQ_STATUS, 0, 0, 2).is_ok());
    assert_eq!(c.calls.len(), 3);
    assert!(matches!(
        c.calls[1],
        Call::CtrlIn {
            req: REQ_STATUS,
            ..
        }
    ));
}

#[test]
fn i2c_reads_come_from_queue_then_zero() {
    let mut c = FakeCard::new();
    c.i2c_reads.extend([0x7a, 0x2a]);
    assert_eq!(c.control_in(REQ_I2C_R, 0xc166, 0x10, 1).unwrap(), [0x7a]);
    assert_eq!(c.control_in(REQ_I2C_R, 0xc166, 0x10, 1).unwrap(), [0x2a]);
    assert_eq!(c.control_in(REQ_I2C_R, 0xc166, 0x10, 1).unwrap(), [0x00]);
}

#[test]
fn shutdown_probe_answers_after_n_probes() {
    let mut c = FakeCard::new();
    c.shutdown_ok_after = 2;
    let probe = [REQ_I2C_W, 0x66, 0xc5, 0x10, 0xab, 0xa9, 0x0f, 0xa4, 0x55];
    c.control_out(REQ_I2C_W, 0, 0, &probe).unwrap();
    assert_eq!(c.control_in(REQ_I2C_R, 0xc366, 0x10, 3).unwrap(), [0, 0, 0]);
    c.control_out(REQ_I2C_W, 0, 0, &probe).unwrap();
    assert_eq!(
        c.control_in(REQ_I2C_R, 0xc366, 0x10, 3).unwrap(),
        [0x33, 0x44, 0x55]
    );
}
