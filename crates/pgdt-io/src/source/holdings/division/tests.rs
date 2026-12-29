use super::*;

/// What `division` has given out: readers counted, scanning now and claiming,
/// and tasks.
fn taken(division: &Arc<Division>) -> (usize, usize, usize, usize) {
    let taken = *division.lock();
    (taken.seated, taken.scanning, taken.claimed, taken.tasks)
}

/// **Tasks take the threads the readers scanning leave them, and a fold is
/// counted whole while it scans on fewer**: its leader alone before it and after
/// it, and nothing held once each guard is dropped.
#[test]
fn tasks_take_the_threads_the_readers_leave() {
    let division = Arc::new(Division::default());
    let leader = Scanning::begin(&division);
    let mut tasks: Vec<TaskSeat> = std::iter::from_fn(|| division.task(7)).collect();
    assert_eq!(taken(&division), (1, 1, 0, 6));

    let fold = leader.leads(7);
    assert_eq!(taken(&division), (7, 0, 0, 6), "it scans nothing yet");
    assert!(fold.take(0), "the leader's thread is a piece's");
    assert!(division.task(7).is_none() && !fold.take(1), "all are taken");
    for scanning in 1..7 {
        tasks.pop();
        assert!(division.task(7).is_none(), "the next is the fold's, at {scanning}");
        assert!(fold.take(scanning), "at {scanning}");
        assert_eq!(fold.take(scanning + 1), scanning == 6, "with no task out, no bound of its own");
    }
    assert_eq!(taken(&division), (7, 8, 0, 0));

    assert!(fold.take(2), "five of its pieces are done");
    let four: Vec<TaskSeat> = std::iter::from_fn(|| division.task(7)).collect();
    assert_eq!((four.len(), taken(&division)), (4, (7, 3, 0, 4)), "what no piece scans on");
    drop(fold);
    assert_eq!(taken(&division), (1, 1, 0, 4));
    drop((leader, four));
    assert_eq!(taken(&division), (0, 0, 0, 0));
}

/// **A fold waiting for a thread hears of a task's end**, and once its own pieces
/// leave it one it leaves the tasks what it claimed.
#[tokio::test]
async fn a_fold_waiting_hears_of_a_thread_given_back() {
    let division = Arc::new(Division::default());
    let leader = Scanning::begin(&division);
    let tasks = [division.task(3), division.task(3)];
    let fold = leader.leads(3);
    assert!(fold.take(0) && !fold.take(1));
    let [one, two] = tasks;

    let freed = fold.freed();
    drop(one);
    freed.await;
    assert!(division.task(3).is_none(), "claimed");
    assert!(fold.take(1) && !fold.take(2));

    assert!(fold.take(0), "its own pieces are done");
    assert!(division.task(3).is_some(), "given up");
    drop((fold, two));
}

/// **Two folds and the tasks divide one count**, each fold's threads the other's
/// to wait for.
#[test]
fn two_folds_divide_one_count_with_the_tasks() {
    let division = Arc::new(Division::default());
    let (one, two) = (Scanning::begin(&division), Scanning::begin(&division));
    let (one, two) = (one.leads(4), two.leads(4));
    let _task = division.task(4).expect("nothing scans");
    assert!(one.take(0) && two.take(0) && two.take(1));
    assert_eq!(taken(&division), (8, 3, 0, 1));
    assert!(!one.take(1));
    assert!(two.take(0) && one.take(1), "the other's pieces are done");
}
