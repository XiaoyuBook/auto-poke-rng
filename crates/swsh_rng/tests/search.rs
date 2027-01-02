//! 搜索的分块、合并、截断和取消，以及生成器对无效条件的拒绝。

mod support;

use std::{
    cell::RefCell,
    sync::atomic::{AtomicU64, Ordering},
};

use support::{
    setups::setup_of,
    vectors::{scenarios, state_of},
};
use swsh_rng::{
    encounter::Weather,
    filter::Filter,
    generate::{Generator, NATURES, Setup, SetupError, Target},
    jump::jump,
    mark::Mark,
    names::{self, Category},
    prng::State,
    search::{CHUNK_FRAMES, Hit, SearchOutput, search},
};

/// 有气场、有雨、要飞行的明雷，走到的分支最多。
fn sample() -> (Setup, State) {
    let scenarios = scenarios();
    let cases = scenarios["overworld"].as_array().unwrap();
    let case = cases.iter().find(|case| case["name"] == "sample-symbol");
    let case = case.unwrap();
    (setup_of(case), state_of(case))
}

fn adamant() -> Filter {
    Filter {
        nature: Some(3),
        ..Filter::default()
    }
}

fn run(generator: &Generator, filter: &Filter, origin: State, last: u64) -> SearchOutput {
    search(
        generator,
        filter,
        origin,
        0..=last,
        usize::MAX,
        &|| false,
        &|_| (),
    )
}

fn with_threads<T: Send>(threads: usize, work: impl FnOnce() -> T + Send) -> T {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads);
    pool.build().unwrap().install(work)
}

/// 与逐帧计算相同，与线程数无关，跨块不重不漏。
#[test]
fn results_do_not_depend_on_thread_count() {
    let (setup, origin) = sample();
    let generator = Generator::new(&setup).unwrap();
    let filter = adamant();
    let last = 5 * CHUNK_FRAMES + 17;
    let expected: Vec<_> = (0..=last)
        .map(|advances| Hit {
            advances,
            frame: generator.generate(jump(origin, advances)),
        })
        .filter(|hit| filter.accepts(&hit.frame))
        .collect();
    assert!(expected.len() > 1000);
    for threads in [1, 2, 7, 16] {
        let output = with_threads(threads, || run(&generator, &filter, origin, last));
        assert_eq!(output.hits, expected, "{threads} 个线程");
        assert!(!output.truncated && !output.cancelled);
        for limit in [0, 1, 100, expected.len() - 1, expected.len()] {
            let limited = with_threads(threads, || {
                search(
                    &generator,
                    &filter,
                    origin,
                    0..=last,
                    limit,
                    &|| false,
                    &|_| (),
                )
            });
            assert_eq!(
                limited.hits,
                expected[..limit],
                "{threads} 个线程，上限 {limit}"
            );
            assert_eq!(limited.truncated, limit < expected.len());
        }
    }
    // 起点不在块边界上也一样。
    let middle = search(
        &generator,
        &filter,
        origin,
        100..=last,
        usize::MAX,
        &|| false,
        &|_| (),
    );
    let tail: Vec<_> = expected
        .into_iter()
        .filter(|hit| hit.advances >= 100)
        .collect();
    assert_eq!(middle.hits, tail);
}

/// 取消之后不再开始新的块，已经给出的是完整结果的开头一段。
#[test]
fn cancelling_takes_effect_within_one_chunk() {
    let (setup, origin) = sample();
    let generator = Generator::new(&setup).unwrap();
    let filter = Filter::default();
    let last = 40 * CHUNK_FRAMES;
    for allowed in [0, 1, 5, 20] {
        for threads in [1, 4] {
            let started = AtomicU64::new(0);
            let output = with_threads(threads, || {
                search(
                    &generator,
                    &filter,
                    origin,
                    0..=last,
                    usize::MAX,
                    &|| started.fetch_add(1, Ordering::Relaxed) >= allowed,
                    &|_| (),
                )
            });
            assert!(output.cancelled && !output.truncated);
            let found = output.hits.len() as u64;
            assert!(found.is_multiple_of(CHUNK_FRAMES));
            assert!(
                found <= allowed * CHUNK_FRAMES,
                "{threads} {allowed} {found}"
            );
            if threads == 1 {
                assert_eq!(found, allowed * CHUNK_FRAMES);
            }
            let advances = output.hits.iter().map(|hit| hit.advances);
            assert!(advances.eq(0..found), "中间缺了一段");
        }
    }
}

#[test]
fn progress_only_grows_and_ends_at_the_total() {
    let (setup, origin) = sample();
    let generator = Generator::new(&setup).unwrap();
    let seen = RefCell::new(vec![0]);
    let (first, last) = (7, 100 * CHUNK_FRAMES);
    search(
        &generator,
        &adamant(),
        origin,
        first..=last,
        usize::MAX,
        &|| false,
        &|done| seen.borrow_mut().push(done),
    );
    let seen = seen.into_inner();
    assert!(
        seen.is_sorted_by(|a, b| a < b) && seen.len() > 2,
        "{seen:?}"
    );
    assert_eq!(seen.last(), Some(&(last - first + 1)));
}

#[test]
fn ranges_at_both_ends_are_handled() {
    let (setup, origin) = sample();
    let generator = Generator::new(&setup).unwrap();
    let all = Filter::default();
    let find = |range| search(&generator, &all, origin, range, 20_000, &|| false, &|_| ());
    #[allow(clippy::reversed_empty_ranges)] // 就是要测空范围。
    let empty = find(1..=0);
    assert_eq!(empty, SearchOutput::default());
    let end = find(u64::MAX - 9000..=u64::MAX);
    assert_eq!(end.hits.len(), 9001);
    assert_eq!(end.hits[9000].advances, u64::MAX);
    assert_eq!(end.hits[9000].frame.state, jump(origin, u64::MAX));
    let whole = find(0..=u64::MAX);
    assert!(whole.truncated);
    assert_eq!(whole.hits.len(), 20_000);
}

/// 无效的区域、天气、物种在计算之前拒绝，不给出似是而非的结果。
#[test]
fn invalid_setups_are_rejected() {
    let (setup, _) = sample();
    let error = |change: &dyn Fn(&mut Setup)| {
        let mut changed = setup.clone();
        change(&mut changed);
        Generator::new(&changed).err()
    };
    assert_eq!(error(&|_| ()), None);
    let unknown = error(&|setup| setup.area = "rolling fields".to_owned());
    assert_eq!(unknown, Some(SetupError::UnknownArea));
    // 一号道路只有普通天气，没有雪。
    let snow = error(&|setup| {
        setup.area = "Route 1".to_owned();
        setup.weather = Weather::Snowstorm;
    });
    assert_eq!(snow, Some(SetupError::NoEncounters));
    let wrong_species = error(&|setup| {
        setup.area = "Giant's Seat".to_owned();
        setup.weather = Weather::Overcast;
        setup.target = Target::Static {
            species: "Mewtwo".to_owned(),
        };
    });
    assert_eq!(wrong_species, Some(SetupError::SpeciesNotHere));
}

/// 结果里的证章和性格都要能查到中文名。
#[test]
fn every_mark_and_nature_has_a_name() {
    let marks: Vec<_> = Mark::all().collect();
    assert_eq!(marks.len(), 33);
    for mark in marks {
        assert!(names::zh(Category::Mark, mark.key()).is_some());
        assert_eq!(Mark::from_key(mark.key()), Some(mark));
    }
    assert_eq!(Mark::from_key("None"), None);
    for nature in NATURES {
        assert!(names::zh(Category::Nature, nature).is_some(), "{nature}");
    }
}
