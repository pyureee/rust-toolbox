# Auto Boss Cards

Picks the best card bonuses for the boss you are about to fight.

## How to use it

1. Type `/8 bcards` to open the settings.
2. Enter the magic resistance of your healer. Not sure? Leave it.
3. Leave both card bonuses on Automatic, or pick one yourself. Your pick stays for every boss.

The cards in your deck stay as they are, unless you turn on **Also change my deck**.

## How it chooses

- It compares whole sets of bonuses and takes the one with the most damage. A bonus for one boss type is only used when it really gives more.
- It counts normal hits and critical hits, with the usual critical hit rate of your class.
- A bonus that is only up some of the time counts for the time it is up.
- Healers get the most magic defense first.
- Having many cards is no problem. Choosing takes a moment at most.

## When it changes

- Bosses come first. Other big monsters only count when no boss is near. The one with the boss bar is always the right one.
- When you walk from one boss to another, it changes for the one you are close to.
- In a dungeon it works out the bosses ahead of time, so the change starts soon after a boss appears.
- In Exalted Dreadspire it gets ready for the next boss as soon as that boss is announced.
- It never changes anything in combat. It waits until the fight is over.
- If you die, it changes a few seconds after you are back, so the next try has the right cards.
- If you change cards yourself, it leaves them alone until the next boss.

## When nothing happens

If a boss is there and it can't choose cards, it tells you why in chat. These are the most common reasons:

- **I was started after you logged in.** The game only sends your skills when you log in. Go back to the character list and log in again.
- **The game has not sent your cards yet.** It keeps asking by itself. You can also type `/8 bcards refresh`.
- **Your deck has a card that is not complete.** Then it only changes the card bonuses. Take that card out, and it can change your deck again.

`/8 bcards refresh` shows what it is waiting for.

## Commands

| Type this | What it does |
| --- | --- |
| `/8 bcards` or `/8 bcards ui` | Opens the settings |
| `/8 bcards refresh` | Reads your cards again and shows how things stand |
| `/8 bcards mresist 5000` | Tells it the magic resistance of your healer |

You can also type `bosscards` instead of `bcards`.

Made by Vampic. Rebuilt in Rust for Rust Toolbox.
