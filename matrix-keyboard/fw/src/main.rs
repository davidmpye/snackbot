#![no_std]
#![no_main]
use defmt::{error, info, warn};
use embedded_hal_1::delay::DelayNs;
use embedded_hal_1::i2c::I2c;

use core::sync::atomic::{AtomicBool, Ordering};
use core::unreachable;
use static_cell::{ConstStaticCell, StaticCell};

use embassy_executor::Spawner;

use embassy_sync::{blocking_mutex::raw::ThreadModeRawMutex, signal::Signal};
use embassy_time::{Delay, Duration, Timer};

use embassy_usb::class::hid::{
    HidReader, HidReaderWriter, HidWriter, ReportId, RequestHandler, State,
};
use embassy_usb::control::OutResponse;
use embassy_usb::{Config as UsbConfig, Handler, UsbDevice};

use embassy_futures::select::{select3, Either3};
use embassy_rp::bind_interrupts;
use embassy_rp::gpio::{AnyPin, Input, Level, Output, Pin, Pull};
use embassy_rp::i2c::{self, Config, InterruptHandler};
use embassy_rp::peripherals::{I2C0, PIN_16, PIN_17, USB};
use embassy_rp::usb;
use embassy_rp::usb::{Driver as UsbDriver, InterruptHandler as UsbInterruptHandler};
use usbd_hid::descriptor::{KeyboardReport, SerializedDescriptor};

use core::str::FromStr;

use embassy_time::Instant;

use lcd_lcm1602_i2c::sync_lcd::Lcd;

use heapless::{String, Vec};
//NB if we use second core, this mutex is not suitable
static DISPLAY_TEXT: Signal<ThreadModeRawMutex, String<256>> = Signal::new();
static BACKLIGHT_SETTING: Signal<ThreadModeRawMutex, bool> = Signal::new();

const SCROLL_INTERVAL: Duration = Duration::from_millis(750);
const MAX_LINE_LEN:usize = 16;
const MAX_LINES:usize = 10;


use postcard_rpc::{
    define_dispatch,
    header::VarHeader,
    server::{
        impls::embassy_usb_v0_3::{
            dispatch_impl::{WireRxBuf, WireRxImpl, WireSpawnImpl, WireStorage, WireTxImpl},
            PacketBuffers,
        },
        Dispatch, Sender, Server,
    },
};

use keyboard_icd::{
    ServiceModeTopic, SetBacklight, SetText, ENDPOINT_LIST, TOPICS_IN_LIST, TOPICS_OUT_LIST,
};

use {defmt_rtt as _, panic_probe as _};

type AppDriver = usb::Driver<'static, USB>;
type BufStorage = PacketBuffers<1024, 1024>;
static PBUFS: ConstStaticCell<BufStorage> = ConstStaticCell::new(BufStorage::new());
static STORAGE: AppStorage = AppStorage::new();
type AppStorage = WireStorage<ThreadModeRawMutex, AppDriver, 256, 256, 64, 256>;
type AppTx = WireTxImpl<ThreadModeRawMutex, AppDriver>;
type AppRx = WireRxImpl<AppDriver>;
type AppServer = Server<AppTx, AppRx, WireRxBuf, MyApp>;

const KEYPAD_MATRIX: [[u8; 7]; 3] = [
    [0x04u8, 0x05u8, 0x06u8, 0x07u8, 0x08u8, 0x09u8, 0x0Au8], //A->G
    [0x27u8, 0x1eu8, 0x1fu8, 0x20u8, 0x21u8, 0x52u8, 0x51u8], //0->4, up arrow, down arrow
    [0x22u8, 0x23u8, 0x24u8, 0x25u8, 0x26u8, 0x28u8, 0x29u8], //5->9, enter, escape
];

bind_interrupts!(struct Irqs {
    USBCTRL_IRQ => UsbInterruptHandler<USB>;
    I2C0_IRQ => InterruptHandler<I2C0>;
});

pub struct Context {
    //Probably not useful
}

define_dispatch! {
    app: MyApp;
    spawn_fn: spawn_fn;
    tx_impl: AppTx;
    spawn_impl: WireSpawnImpl;
    context: Context;

    endpoints: {
        list: ENDPOINT_LIST;
        | EndpointTy                | kind        | handler                     |
        | ----------                | ----        | -------                     |
        | SetBacklight              | blocking    | set_backlight               |
        | SetText                   | blocking    | set_text                    |

    };
    topics_in: {
        list: TOPICS_IN_LIST;
        | TopicTy                   | kind      | handler                       |
        | ----------                | ----      | -------                       |
    };
    topics_out: {
        list: TOPICS_OUT_LIST;
    };
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let p = embassy_rp::init(Default::default());

    // Create the driver, from the HAL.
    let driver = UsbDriver::new(p.USB, Irqs);

    // Create embassy-usb Config
    let mut config = UsbConfig::new(0xDEAD, 0xBEEF);

    config.manufacturer = Some("Snackbot");
    config.product = Some("matrix-keyboard"); //To
    config.serial_number = Some("12345678");

    config.device_class = 0xEF;
    config.device_sub_class = 0x02;
    config.device_protocol = 0x01;
    config.composite_with_iads = true;

    let request_handler = MyRequestHandler {};
    static DEVICE_HANDLER: StaticCell<MyDeviceHandler> = StaticCell::new();

    static STATE: StaticCell<State> = StaticCell::new();
    let state = STATE.init(State::new());

    let pbufs = PBUFS.take();

    //We use init_without_build because init consumes the driver, and creates (and doesn't return) a builder otherwise
    let (mut builder, tx_impl, rx_impl) =
        STORAGE.init_without_build(driver, config, pbufs.tx_buf.as_mut_slice());
    let device_handler = DEVICE_HANDLER.init(MyDeviceHandler::new());
    builder.handler(device_handler);

    let context = Context {};

    let dispatcher = MyApp::new(context, spawner.into());
    let vkk = dispatcher.min_key_len();

    let mut server: AppServer = Server::new(
        tx_impl,
        rx_impl,
        pbufs.rx_buf.as_mut_slice(),
        dispatcher,
        vkk,
    );

    //Set up our HID device on the builder
    let config = embassy_usb::class::hid::Config {
        report_descriptor: KeyboardReport::desc(),
        request_handler: None,
        poll_ms: 60,
        max_packet_size: 64,
    };

    let hid: HidReaderWriter<'_, UsbDriver<'_, USB>, 1, 8> =
        HidReaderWriter::<_, 1, 8>::new(&mut builder, state, config);

    // Build the builder - USB device will be run by usb_task
    let usb: UsbDevice<'_, UsbDriver<'_, USB>> = builder.build();

    //Description for the matrix keyboard and how the row/columns map to GPIOs
    let col_pins = [
        Output::new(p.PIN_21, Level::Low),
        Output::new(p.PIN_20, Level::Low),
        Output::new(p.PIN_19, Level::Low),
    ];
    let row_pins = [
        Input::new(p.PIN_0, Pull::Down),
        Input::new(p.PIN_1, Pull::Down),
        Input::new(p.PIN_2, Pull::Down),
        Input::new(p.PIN_3, Pull::Down),
        Input::new(p.PIN_4, Pull::Down),
        Input::new(p.PIN_5, Pull::Down),
        Input::new(p.PIN_6, Pull::Down),
        Input::new(p.PIN_7, Pull::Down),
    ];

    let led_pin = Output::new(p.PIN_25, Level::Low);

    let (reader, writer) = hid.split();

    //USB device handler task
    spawner.must_spawn(usb_task(usb));
    //USB HID reader task
    spawner.must_spawn(reader_task(reader, request_handler));
    //USB HID writer task
    spawner.must_spawn(writer_task(writer, col_pins, row_pins, led_pin));
    //I2C LCD driver task
    spawner.must_spawn(i2c_task(p.I2C0, p.PIN_17, p.PIN_16));
    //Service mode switch topic task
    spawner.must_spawn(servicemode_switch_task(p.PIN_22.degrade(), server.sender()));

    //Postcard server mainloop just runs here
    loop {
        let _ = server.run().await;
    }
}

#[embassy_executor::task]
async fn servicemode_switch_task(service_mode_pin: AnyPin, sender: Sender<AppTx>) {
    let mut async_input: Input<'_> = Input::new(service_mode_pin, Pull::None);
    let mut msg_count = 0u8;
    loop {
        async_input.wait_for_low().await;
        //Send signal service mode enabled
        let _ = sender
            .publish::<ServiceModeTopic>(msg_count.into(), &true)
            .await;
        msg_count = msg_count.wrapping_add(1);
        async_input.wait_for_high().await;
        //Send signal service mode DISABLED
        let _ = sender
            .publish::<ServiceModeTopic>(msg_count.into(), &false)
            .await;
        msg_count = msg_count.wrapping_add(1);
    }
}

type MyUsbDriver = UsbDriver<'static, USB>;
type MyUsbDevice = UsbDevice<'static, MyUsbDriver>;
type MyHidWriter = HidWriter<'static, MyUsbDriver, 8>;
type MyHidReader = HidReader<'static, MyUsbDriver, 1>;

#[embassy_executor::task]
async fn usb_task(mut usb: MyUsbDevice) -> ! {
    usb.run().await
}

#[embassy_executor::task]
async fn reader_task(reader: MyHidReader, mut request_handler: MyRequestHandler) -> ! {
    reader.run(false, &mut request_handler).await;
}

//These are handlers for the Postcard-RPC endpoints
fn set_backlight(_context: &mut Context, _header: VarHeader, rqst: bool) {
    BACKLIGHT_SETTING.signal(rqst);
}

fn set_text(_context: &mut Context, _header: VarHeader, rqst: String<256>) {
    DISPLAY_TEXT.signal(rqst);
}

struct ScrollContext {
    pub message: Option<Vec<String<MAX_LINE_LEN>, MAX_LINES>>,
    pub next_line_to_display_index: usize,
    pub next_scroll_instant: Instant,
}

#[embassy_executor::task]
async fn i2c_task(interface: I2C0, scl: PIN_17, sda: PIN_16) {
    //Initialise the I2C0 peripheral on GPIO16(SDA) and GPIO17(SCL)
    let mut i2c = i2c::I2c::new_async(interface, scl, sda, Irqs, Config::default());

    if let Ok(mut lcd) = Lcd::new(&mut i2c, &mut Delay)
        .with_address(0x27)
        .with_cursor_on(false)
        .with_rows(2)
        .init()
    {
        info!("Found I2C LCD at address 0x27");
        let _ = lcd.backlight(lcd_lcm1602_i2c::Backlight::On);
        let _ = lcd.clear();

        //Initialise scroll context
        let mut scroll_context = ScrollContext {
            message: None,
            next_line_to_display_index: 0,
            next_scroll_instant: Instant::MIN,
        };

        //Function main loop, awaiting a new message/backlight setting, or a timeout (used to trigger scroll)
        loop {
            match select3(
                DISPLAY_TEXT.wait(),
                BACKLIGHT_SETTING.wait(),
                Timer::at(scroll_context.next_scroll_instant),
            )
            .await
            {
                Either3::First(msg) => {
                    //New message arrived, set up the context
                    match msg.len() {
                        0 => {
                            scroll_context.message = None;
                        }
                        _ => {
                            scroll_context.next_line_to_display_index = 0;
                            //Split the message into lines
                            let mut lines: Vec<String<MAX_LINE_LEN>, MAX_LINES> = Vec::new();
                            for maybe_line in msg.split('\n') {
                                if let Ok(line) = String::from_str(maybe_line) {
                                    if lines.push(line).is_err() {
                                        error!("Unable to store line in context");
                                    }
                                } else {
                                    error!("Invalid string passed in message");
                                }
                            }
                            scroll_context.message = Some(lines);
                        }
                    }
                    //Trigger an immediate update on the next select3
                    scroll_context.next_scroll_instant = Instant::now();
                }
                Either3::Second(setting) => {
                    let _ = lcd.backlight(if setting {
                        lcd_lcm1602_i2c::Backlight::On
                    } else {
                        lcd_lcm1602_i2c::Backlight::Off
                    });
                }
                Either3::Third(_) => {
                    //Scroll timer fired
                    scroll_display(&mut lcd, &mut scroll_context).await;
                }
            }
        }
    } else {
        warn!("Unable to locate I2C LCD at address 0x27");
    }
}

async fn scroll_display<I: I2c, D: DelayNs>(lcd: &mut Lcd<'_, I, D>, context: &mut ScrollContext) {
    match context.message {
        Some(ref lines) => {
            let index = context.next_line_to_display_index;

            let top_line: &str;
            let bottom_line: &str;

            //If message is 1 or 2 lines long, just display it all without any scroll functionality
            if lines.len() < 3 {
                top_line =  lines.get(0).map(|s| s.as_str()).unwrap_or("");
                bottom_line = lines.get(1).map(|s| s.as_str()).unwrap_or("");
                 //Scroll interval into far future.
                context.next_scroll_instant = Instant::now() + Duration::from_secs(86400);
                display_lines(lcd, top_line, bottom_line).await;
                return;
            }
            if index > lines.len() {
                //All of message has been displayed. 
                //Blank screen, wait 2 scroll intervals and start again.
                let _ = lcd.clear();
                context.next_scroll_instant = Instant::now() + SCROLL_INTERVAL * 2;
                context.next_line_to_display_index = 0;
                return;
            }
            //Ongoing scrolling required
            if index < lines.len() {
                if index == 0 {
                    //If we are right at the start of the message, then just display the first line at the top.
                    top_line = lines[0].as_str();
                    bottom_line = "";
                }
                else {
                    //Standard scrolling - move last line up, new line on bototm line.
                    top_line = lines[index-1].as_str();
                    bottom_line = lines[index].as_str();
                }
                //Advance line index and set standard scroll interval
                context.next_line_to_display_index += 1 ;
                context.next_scroll_instant = Instant::now() + SCROLL_INTERVAL;
            }
            else { 
                //index == line.len()
                //All of message is now displayed, but we need to scroll the last line to the top.
                top_line = lines[index-1].as_str();
                bottom_line = "";
                context.next_line_to_display_index += 1 ;
                context.next_scroll_instant = Instant::now() + SCROLL_INTERVAL;
            }
            display_lines(lcd, top_line, bottom_line).await;
        }
        None => {
            //There was no valid message, so set the timer to a day
            //If a new message arrives, we will set the timer correctly there.
            context.next_scroll_instant = Instant::now() + Duration::from_secs(86400);
        }
    };
}

async fn display_lines<I: I2c, D: DelayNs>(
    lcd: &mut Lcd<'_, I, D>,
    top_line: &str,
    bottom_line: &str,
) {
    let _ = lcd.clear();

    let _ = lcd.set_cursor(0, 0);
    let _ = lcd.write_str(top_line);
    let _ = lcd.set_cursor(1, 0);
    let _ = lcd.write_str(bottom_line);
}

#[embassy_executor::task]
async fn writer_task(
    mut writer: MyHidWriter,
    mut col_pins: [Output<'static>; 3],
    mut row_pins: [Input<'static>; 8],
    mut led_pin: Output<'static>,
) -> ! {
    loop {
        let pressed_keys = get_pressed_keys(&mut col_pins, &mut row_pins);
        if pressed_keys != [0x00u8; 6] {
            //flash led
            led_pin.set_high();
        }

        let report = KeyboardReport {
            keycodes: pressed_keys,
            leds: 0,
            modifier: 0,
            reserved: 0,
        };

        // Send the report.
        match writer.write_serialize(&report).await {
            Ok(()) => {}
            Err(e) => warn!("Failed to send report: {:?}", e),
        };
        Timer::after(Duration::from_millis(5)).await;
        led_pin.set_low();
    }
}

fn get_pressed_keys(col_pins: &mut [Output; 3], row_pins: &mut [Input; 8]) -> [u8; 6] {
    let mut pressed_keys = [0x00u8; 6];
    let mut pressed_key_count = 0;
    for (col_pin, keypad_col) in core::iter::zip(col_pins.iter_mut(), KEYPAD_MATRIX) {
        //For each column of the matrix keypad, set the column pin high, then scan the row pins to see
        //which buttons are pressed
        col_pin.set_high();
        for (row_pin, keypad_val) in core::iter::zip(row_pins.iter(), keypad_col) {
            if row_pin.is_high() {
                if pressed_key_count == 6 {
                    //If we already have 6 keys pressed, we cannot accept another keypress
                    //Return an array of KEY_ERR_OVF to indicate this to the OS
                    warn!("Too many keys pressed");
                    return [0x01; 6];
                }
                pressed_keys[pressed_key_count] = keypad_val;
                pressed_key_count += 1;
            }
        }
        col_pin.set_low();
    }
    pressed_keys
}

struct MyRequestHandler {}

impl RequestHandler for MyRequestHandler {
    fn get_report(&mut self, id: ReportId, _buf: &mut [u8]) -> Option<usize> {
        info!("Get report for {:?}", id);
        None
    }

    fn set_report(&mut self, id: ReportId, data: &[u8]) -> OutResponse {
        info!("Set report for {:?}: {=[u8]}", id, data);
        OutResponse::Accepted
    }

    fn set_idle_ms(&mut self, id: Option<ReportId>, dur: u32) {
        info!("Set idle rate for {:?} to {:?}", id, dur);
    }

    fn get_idle_ms(&mut self, id: Option<ReportId>) -> Option<u32> {
        info!("Get idle rate for {:?}", id);
        None
    }
}

struct MyDeviceHandler {
    configured: AtomicBool,
}

impl MyDeviceHandler {
    fn new() -> Self {
        MyDeviceHandler {
            configured: AtomicBool::new(false),
        }
    }
}

impl Handler for MyDeviceHandler {
    fn enabled(&mut self, enabled: bool) {
        self.configured.store(false, Ordering::Relaxed);
        if enabled {
            info!("Device enabled");
        } else {
            info!("Device disabled");
        }
    }

    fn reset(&mut self) {
        self.configured.store(false, Ordering::Relaxed);
        info!("Bus reset, the Vbus current limit is 100mA");
    }

    fn addressed(&mut self, addr: u8) {
        self.configured.store(false, Ordering::Relaxed);
        info!("USB address set to: {}", addr);
    }

    fn configured(&mut self, configured: bool) {
        self.configured.store(configured, Ordering::Relaxed);
        if configured {
            info!(
                "Device configured, it may now draw up to the configured current limit from Vbus."
            )
        } else {
            info!("Device is no longer configured, the Vbus current limit is 100mA.");
        }
    }
}
