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
                "404: Snack\nmissing, please\ninsert GBP",
                "Buy snacks.\nBuild stuff.",
                "One does not\nsimply walk past\nsnacks.",
                "Your lack of\nsnacks disturbs\nme.",
                "Resistance is \nfutile.\nInsert GBP.",
                "These are not\nthe snacks you\nare looking for",
                "Do. Or do not.\nBuy snacks.\nThere is no try."    
            ],
            thankyou_messages : vec![
                "Thank you.\nLive long and\nprosper.",
                "Make it so.\nSale complete.",
                "Sale complete.\nAchievement\nunlocked!",
                "+10 XP\n+1 Snack",
                "Very snack. Wow.",
                "200: Snack found",
                "Server fund +1",
                "Snack.\nHack.\nRepeat.",
                "May the snacks\nbe with you",
                "You have\nchosen wisely",
                "Live long\nand snack",
                "SNACK.EXE\nrunning",
                "Resistance\nis delicious",
                "One small\nsnack for man",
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

