use rand::RngExt;

pub struct MessageGenerator {
    welcome_messages: Vec<&'static str>,
    thankyou_messages: Vec<&'static str>,
}

impl MessageGenerator {
    pub fn new() -> Self {
        Self {
            welcome_messages :vec![
                "sudo buy snack",
                "404: Snack missing
                Please insert GBP",
                "Buy snacks. Build stuff.",
                "One does not simply\nwalk past snacks.",
                "Your lack of snacks\ndisturbs me.",
                "Resistance is futile.\nInsert GBP.",
                "These aren't the\nsnacks you're after.",
                "Do. Or do not.\nBuy snacks. There is no try."    
            ],
            thankyou_messages : vec![
                "Thank you.\nLive long and prosper.",
                "Make it so.\nTransaction complete.",
                "Transaction complete.\nAchievement unlocked!",
                "+10 XP\n+1 Snack",
                "Much appreciated.\nVery snack. Wow.",
                "200: Snack found",
                "Server fund +1",
                "Snack. Hack. Repeat.",
            ],
        }
    }   

    pub fn get_welcome_message(&self) ->  (&'static str) {
        let random_index = rand::rng().random_range(0..self.welcome_messages.len());
        self.welcome_messages[random_index]
    }

    pub fn get_thankyou_message(&self) -> (&'static str) {
        let random_index = rand::rng().random_range(0..self.thankyou_messages.len());
        self.thankyou_messages[random_index]
    }

}

