use postcard_rpc::{
    header::VarSeqKind,
    host_client::{HostClient, HostErr},
    standard_icd::{PingEndpoint, WireError, ERROR_PATH},
};

use keyboard_icd::{SetBacklight, SetText};

use std::convert::Infallible;

use heapless::String as HeaplessString;

pub enum LcdCommand {
    SetText(String),
    SetBackLight(bool),
}

#[derive(Debug)]
pub enum LcdClientError<E> {
    Comms(HostErr<WireError>),
    Endpoint(E),
}

impl<E> From<HostErr<WireError>> for LcdClientError<E> {
    fn from(value: HostErr<WireError>) -> Self {
        Self::Comms(value)
    }
}

pub struct LcdDriver {
    pub driver: HostClient<WireError>,
}

impl LcdDriver {
    pub fn new() -> Result<Self, String> {
        match HostClient::try_new_raw_nusb(
            |c| c.product_string() == Some("matrix-keyboard"),
            ERROR_PATH,
            8,
            VarSeqKind::Seq2,
        ) {
            Ok(driver) => Ok(Self { driver }),
            Err(x) => Err(x),
        }
    }

    pub async fn ping(&mut self, seq: u32) -> bool {
        let val = self.driver.send_resp::<PingEndpoint>(&seq).await;
        match val {
            Ok(num) => {
                if num == seq {
                    true
                } else {
                    //Wrong sequence number....
                    false
                }
            }
            _ => false,
        }
    }

    pub async fn set_backlight(&mut self, on: bool) -> Result<(), LcdClientError<Infallible>> {
        let _res = self.driver.send_resp::<SetBacklight>(&on).await?;
        Ok(())
    }

    pub async fn set_text(
        &mut self,
        message: String
    ) -> Result<(), LcdClientError<Infallible>> {
        if let Ok(msg) = HeaplessString::<256>::try_from(message.as_str()) {
            let _res = self.driver.send_resp::<SetText>(&msg).await?;
            Ok(())
        }
        else {
                Ok(())
        }
    }
}
