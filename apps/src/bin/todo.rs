//! todo: a list of things to do, kept in the app's own file.
//!
//!   todo              the list
//!   todo add TEXT     one more
//!   todo done N       number N is done: off the list
//!   todo clear        an empty list
#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use bee::println;

const FILE: &str = "list.txt";
const MAX_ITEMS: usize = 200;

fn load() -> Vec<String> {
    let text = bee::read_file(FILE).unwrap_or_default();
    String::from_utf8_lossy(&text).lines().filter(|l| !l.trim().is_empty()).map(String::from).collect()
}

fn save(items: &[String]) {
    let mut text = items.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    if !bee::write_file(FILE, text.as_bytes()) {
        println!("todo: the list could not be saved");
        bee::exit(1);
    }
}

fn show(items: &[String]) {
    if items.is_empty() {
        println!("Nothing to do. ('todo add TEXT' adds something)");
    }
    for (i, item) in items.iter().enumerate() {
        println!("{:>3}. {item}", i + 1);
    }
}

#[no_mangle]
pub extern "C" fn main() {
    let args = bee::args();
    let args = args.trim();
    let (command, rest) = args.split_once(' ').unwrap_or((args, ""));
    let rest = rest.trim();
    let mut items = load();
    match command {
        "" => show(&items),
        "add" if !rest.is_empty() => {
            if items.len() >= MAX_ITEMS {
                println!("todo: the list is full ({MAX_ITEMS} things): do some first");
                bee::exit(1);
            }
            items.push(rest.chars().filter(|c| !c.is_control()).take(200).collect());
            save(&items);
            println!("{:>3}. {}", items.len(), items[items.len() - 1]);
        }
        "done" => match rest.parse::<usize>() {
            Ok(n) if (1..=items.len()).contains(&n) => {
                let item = items.remove(n - 1);
                save(&items);
                println!("Done: {item}");
                show(&items);
            }
            _ => {
                println!("todo: there is no number '{rest}' on the list (1 to {})", items.len());
                bee::exit(1);
            }
        },
        "clear" if rest.is_empty() => {
            bee::remove_file(FILE);
            println!("The list is empty.");
        }
        _ => {
            println!("usage: todo | todo add TEXT | todo done N | todo clear");
            bee::exit(2);
        }
    }
}
