use std::collections::BTreeSet;

use proptest::prelude::*;
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::thread::ThreadKey;

use super::*;

fn task(n: u128) -> Item {
    Item::Task(TaskId::from_u128(n))
}

fn core(tab: Tab) -> TabId {
    TabId::Core(tab)
}

#[test]
fn an_open_item_is_shown_again_and_not_opened_twice() {
    let mut strip = Strip::default();
    let first = strip.open(task(1));
    let second = strip.open(task(2));
    assert_eq!(strip.shown(), Some(second));
    assert_eq!(strip.open(task(1)), first);
    assert_eq!(strip.shown(), Some(first));
    assert_eq!(strip.items().count(), 2);
}

#[test]
fn a_new_strip_shows_tasks_and_opens_a_tab_for_each_thread() {
    let mut strip = Strip::default();
    assert_eq!(strip.shown(), Some(core(Tab::Tasks)));
    let run = ThreadKey::run(AgentId::from_u128(1), RunId::from_u128(2));
    let threads = [
        run.clone(),
        run.child("toolu_a"),
        run.child("toolu_b"),
        ThreadKey::run(run.agent, RunId::from_u128(3)),
    ]
    .map(Item::Run);
    let ids = threads.clone().map(|thread| strip.open(thread));
    assert_eq!(strip.items().count(), threads.len());
    assert_eq!(threads.clone().map(|thread| strip.open(thread)), ids);

    strip.show(ids[1]);
    let restored = Strip::restore(strip.saved());
    let items: Vec<&Item> = restored.items().map(|(_, item)| item).collect();
    assert_eq!(items, threads.iter().collect::<Vec<_>>());
    assert_eq!(
        restored.shown().and_then(|id| restored.item(id)),
        Some(&threads[1])
    );
}

#[test]
fn closing_returns_through_recent_tabs_and_skips_closed_background_tabs() {
    let mut strip = Strip::default();
    let (a, b, c) = (
        strip.open(task(1)),
        strip.open(task(2)),
        strip.open(task(3)),
    );
    strip.show(b);
    strip.close(a);
    assert_eq!(strip.shown(), Some(b));
    strip.close(b);
    assert_eq!(strip.shown(), Some(c));
    strip.close(c);
    assert_eq!(strip.shown(), Some(core(Tab::Tasks)));
}

#[test]
fn without_an_earlier_visit_closing_uses_the_right_neighbour_then_the_left() {
    let mut strip = Strip::default();
    strip.close(core(Tab::Tasks));
    assert_eq!(strip.shown(), Some(core(Tab::Budget)));
    let last = strip.open(task(1));
    strip.close(core(Tab::Budget));
    strip.close(last);
    assert_eq!(strip.shown(), Some(core(Tab::Settings)));
}

#[test]
fn following_an_existing_task_returns_to_tasks_even_after_dragging_and_restarting() {
    let mut strip = Strip::default();
    let a = strip.open(task(1));
    let b = strip.open(task(2));
    strip.show(core(Tab::Tasks));
    let order = strip.tabs();
    assert_eq!(strip.open(task(1)), a);
    assert_eq!(strip.tabs(), order);
    strip.move_before(b, Some(a));
    let mut restored = Strip::restore(strip.saved());
    restored.close(restored.find(&task(1)).unwrap());
    assert_eq!(restored.shown(), Some(core(Tab::Tasks)));
    restored.close(core(Tab::Tasks));
    assert_eq!(restored.shown(), restored.find(&task(2)));
    assert_eq!(restored.items().count(), 1);
}

#[test]
fn a_closed_core_tab_is_an_icon_and_comes_back_where_it_was() {
    let mut strip = Strip::default();
    let order = strip.tabs();
    strip.close(core(Tab::Tasks));
    assert!(!strip.tabs().contains(&core(Tab::Tasks)));
    assert_eq!(strip.icons(), [Tab::Tasks]);
    strip.show(core(Tab::Tasks));
    assert_eq!(strip.tabs(), order);
    assert_eq!(strip.shown(), Some(core(Tab::Tasks)));
    assert!(strip.icons().is_empty());
}

#[test]
fn every_tab_may_be_closed_and_any_icon_brings_one_back() {
    let mut strip = Strip::default();
    for id in strip.tabs() {
        strip.close(id);
    }
    assert_eq!((strip.tabs().len(), strip.shown()), (0, None));
    assert_eq!(strip.icons(), Tab::ALL);
    strip.show(core(Tab::Log));
    assert_eq!(strip.shown(), Some(core(Tab::Log)));
}

#[test]
fn a_tab_that_goes_absent_gives_way_to_tasks_and_is_no_icon() {
    let mut strip = Strip::default();
    strip.show(core(Tab::Infra));
    strip.set_absent(BTreeSet::from([Tab::Infra]));
    assert_eq!(strip.shown(), Some(core(Tab::Tasks)));
    assert!(strip.icons().is_empty());
    strip.show(core(Tab::Infra));
    assert_eq!(strip.shown(), Some(core(Tab::Tasks)));
    strip.set_absent(BTreeSet::new());
    strip.close(core(Tab::Infra));
    strip.set_absent(BTreeSet::from([Tab::Infra]));
    strip.set_absent(BTreeSet::new());
    assert_eq!(strip.icons(), [Tab::Infra], "the owner closed it");
}

#[test]
fn a_tab_moves_before_another_or_to_the_end_and_stays_as_shown_as_it_was() {
    let mut strip = Strip::default();
    let item = strip.open(task(1));
    strip.show(core(Tab::Budget));
    strip.move_before(item, Some(core(Tab::Specs)));
    assert_eq!(strip.tabs()[..2], [item, core(Tab::Specs)]);
    strip.move_before(core(Tab::Specs), None);
    assert_eq!(strip.tabs().last(), Some(&core(Tab::Specs)));
    assert_eq!(strip.shown(), Some(core(Tab::Budget)));
}

#[test]
fn next_and_previous_go_round() {
    let mut strip = Strip::default();
    let last = strip.open(task(1));
    assert_eq!(strip.beyond(1), Some(core(Tab::Specs)));
    assert_eq!(strip.beyond(-1), Some(core(Tab::Settings)));
    strip.show(core(Tab::Specs));
    assert_eq!(strip.beyond(-1), Some(last));
}

#[test]
fn a_saved_strip_with_a_tab_missing_twice_or_unknown_still_holds_every_core_tab() {
    let saved: Saved = serde_json::from_str(
        r#"{"tabs":[{"core":{"tab":"tasks","closed":true}},{"core":{"tab":"tasks","closed":false}}],"shown":0}"#,
    )
    .unwrap();
    let strip = Strip::restore(saved);
    assert_eq!(strip.icons(), [Tab::Tasks]);
    assert_eq!(strip.tabs().len(), Tab::ALL.len() - 1);
    assert_eq!(strip.shown(), Some(core(Tab::Specs)));
}

#[test]
fn a_dragged_tab_lands_at_the_nearest_edge() {
    let widths = [100., 50., 80.];
    for (left, at) in [
        (-30., 0),
        (49., 0),
        (52., 1),
        (130., 2),
        (190., 2),
        (900., 3),
    ] {
        assert_eq!(landing(&widths, 2., left), at, "{left}");
    }
}

#[derive(Debug, Clone)]
enum Op {
    Open(u128),
    Show(usize),
    ShowCore(Tab),
    Close(usize),
    Move(usize, Option<usize>),
    Absent(BTreeSet<Tab>),
    Beyond(isize),
    Change(usize, u128),
    Drop(u128),
    Restart,
}

fn a_tab() -> impl Strategy<Value = Tab> {
    prop::sample::select(Tab::ALL.to_vec())
}

fn an_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (0..6u128).prop_map(Op::Open),
        2 => (0..20usize).prop_map(Op::Show),
        2 => a_tab().prop_map(Op::ShowCore),
        4 => (0..20usize).prop_map(Op::Close),
        3 => (0..20usize, prop::option::of(0..20usize)).prop_map(|(a, b)| Op::Move(a, b)),
        1 => prop::collection::btree_set(a_tab(), 0..7).prop_map(Op::Absent),
        1 => (-3..4isize).prop_map(Op::Beyond),
        1 => (0..20usize, 6..9u128).prop_map(|(a, b)| Op::Change(a, b)),
        1 => (0..9u128).prop_map(Op::Drop),
        1 => Just(Op::Restart),
    ]
}

fn run(strip: &mut Strip, op: Op) {
    let at = |strip: &Strip, n: usize| {
        let tabs = strip.tabs();
        (!tabs.is_empty()).then(|| tabs[n % tabs.len()])
    };
    match op {
        Op::Open(n) => {
            strip.open(task(n));
        }
        Op::Show(n) => at(strip, n).into_iter().for_each(|id| strip.show(id)),
        Op::ShowCore(tab) => strip.show(core(tab)),
        Op::Close(n) => at(strip, n).into_iter().for_each(|id| strip.close(id)),
        Op::Move(a, b) => {
            let before = b.and_then(|b| at(strip, b));
            at(strip, a)
                .into_iter()
                .for_each(|id| strip.move_before(id, before));
        }
        Op::Absent(tabs) => strip.set_absent(tabs),
        Op::Beyond(by) => strip.beyond(by).into_iter().for_each(|id| strip.show(id)),
        Op::Change(n, to) => at(strip, n)
            .into_iter()
            .for_each(|id| strip.change(id, task(to))),
        Op::Drop(n) => strip.drop_items(|item| *item == task(n)),
        Op::Restart => {
            let absent = strip.absent.clone();
            *strip = Strip::restore(strip.saved());
            strip.set_absent(absent);
        }
    }
}

proptest! {
    #[test]
    fn restore_selects_the_surviving_page_when_redirects_share_an_address(
        count in 1..8u32,
        shown in 0..8usize,
    ) {
        let mut strip = Strip::default();
        let first = Item::Page("https://example.test/".into());
        strip.open(first.clone());
        let duplicates: Vec<_> = (0..count)
            .map(|n| strip.open(Item::Page(format!("https://example.test/{n}"))))
            .collect();
        for id in &duplicates {
            strip.change(*id, Item::Page("https://EXAMPLE.test:443".into()));
        }
        strip.show(duplicates[shown % duplicates.len()]);

        let restored = Strip::restore(strip.saved());
        prop_assert_eq!(restored.items().count(), 1);
        prop_assert_eq!(restored.shown().and_then(|id| restored.item(id)), Some(&first));
    }

    #[test]
    fn no_sequence_of_operations_loses_a_core_tab_or_shows_a_tab_that_is_not_there(
        ops in prop::collection::vec(an_op(), 0..60)
    ) {
        let mut strip = Strip::default();
        for op in ops {
            run(&mut strip, op);
            let tabs = strip.tabs();
            for tab in Tab::ALL {
                let places = [
                    tabs.iter().filter(|id| **id == core(tab)).count(),
                    strip.icons().iter().filter(|t| **t == tab).count(),
                    usize::from(strip.is_absent(tab)),
                ];
                prop_assert_eq!(places.iter().sum::<usize>(), 1, "{:?} {:?}", tab, strip);
            }
            match strip.shown() {
                Some(id) => prop_assert!(tabs.contains(&id), "{:?}", strip),
                None => prop_assert!(tabs.is_empty(), "{:?}", strip),
            }
            let unique: BTreeSet<TabId> = tabs.iter().copied().collect();
            prop_assert_eq!(unique.len(), tabs.len());
            let history: BTreeSet<_> = strip.recent.iter().copied().collect();
            prop_assert_eq!(history.len(), strip.recent.len());
            prop_assert!(history.is_subset(&unique));
            prop_assert!(!strip.shown().is_some_and(|id| history.contains(&id)));
        }
    }

    #[test]
    fn a_strip_is_the_same_after_a_restart(ops in prop::collection::vec(an_op(), 0..60)) {
        let mut strip = Strip::default();
        for op in ops.into_iter().filter(|op| !matches!(op, Op::Change(..) | Op::Absent(_))) {
            run(&mut strip, op);
        }
        let again = Strip::restore(strip.saved());
        let named = |s: &Strip| -> Vec<(Option<Item>, bool)> {
            s.tabs().iter().map(|id| (s.item(*id).cloned(), s.shown() == Some(*id))).collect()
        };
        prop_assert_eq!(named(&again), named(&strip));
        prop_assert_eq!(again.icons(), strip.icons());
        prop_assert_eq!(again.saved(), strip.saved());
    }
}
