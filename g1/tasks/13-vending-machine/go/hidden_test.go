package g1task

import (
	"reflect"
	"testing"
)

func hiddenStep(t *testing.T, state State, event Event, wantState State, wantOutput Output) {
	t.Helper()
	gotState, gotOutput, err := Step(state, event)
	if err != nil || !reflect.DeepEqual(gotState, wantState) || !reflect.DeepEqual(gotOutput, wantOutput) {
		t.Errorf("Step(%#v, %#v) = %#v, %#v, %v; want %#v, %#v", state, event, gotState, gotOutput, err, wantState, wantOutput)
	}
}

func hiddenStepFails(t *testing.T, state State, event Event, want error) {
	t.Helper()
	_, _, err := Step(state, event)
	if !reflect.DeepEqual(err, want) {
		t.Errorf("Step(%#v, %#v) error = %#v, want %#v", state, event, err, want)
	}
}

func hiddenRun(t *testing.T, events []Event, wantState State, wantOutputs []Output) {
	t.Helper()
	gotState, gotOutputs := Run(events)
	if !reflect.DeepEqual(gotState, wantState) {
		t.Errorf("Run state = %#v, want %#v", gotState, wantState)
	}
	if len(gotOutputs) == 0 && len(wantOutputs) == 0 {
		return
	}
	if !reflect.DeepEqual(gotOutputs, wantOutputs) {
		t.Errorf("Run outputs = %#v, want %#v", gotOutputs, wantOutputs)
	}
}

func TestInsertCoins(t *testing.T) {
	hiddenStep(t, Idle{}, Insert{25}, Collecting{25}, Credit{25})
	hiddenStep(t, Collecting{25}, Insert{100}, Collecting{125}, Credit{125})
	hiddenStep(t, Collecting{125}, Insert{5}, Collecting{130}, Credit{130})
}

func TestInvalidCoin(t *testing.T) {
	hiddenStepFails(t, Idle{}, Insert{3}, InvalidCoin{3})
	hiddenStepFails(t, Collecting{10}, Insert{50}, InvalidCoin{50})
}

func TestChooseVendsWithChange(t *testing.T) {
	hiddenStep(t, Collecting{100}, Choose{"A1"}, Idle{}, Vend{"A1", 35})
	hiddenStep(t, Collecting{150}, Choose{"B1"}, Idle{}, Vend{"B1", 0})
	hiddenStep(t, Collecting{200}, Choose{"A2"}, Idle{}, Vend{"A2", 100})
}

func TestChooseErrors(t *testing.T) {
	hiddenStepFails(t, Collecting{10}, Choose{"C9"}, UnknownProduct{"C9"})
	hiddenStepFails(t, Idle{}, Choose{"a1"}, UnknownProduct{"a1"})
	hiddenStepFails(t, Idle{}, Choose{"A2"}, NotEnoughCredit{100})
	hiddenStepFails(t, Collecting{140}, Choose{"B1"}, NotEnoughCredit{10})
}

func TestCancel(t *testing.T) {
	hiddenStep(t, Collecting{40}, Cancel{}, Idle{}, Refund{40})
	hiddenStepFails(t, Idle{}, Cancel{}, NothingToCancel{})
}

func TestFaultAndRepair(t *testing.T) {
	hiddenStep(t, Collecting{30}, Fault{}, Broken{}, Refund{30})
	hiddenStep(t, Idle{}, Fault{}, Broken{}, Refund{0})
	hiddenStep(t, Broken{}, Repair{}, Idle{}, Ready{})
	hiddenStepFails(t, Idle{}, Repair{}, NotBroken{})
	hiddenStepFails(t, Collecting{5}, Repair{}, NotBroken{})
}

func TestBrokenRefusesEverythingElse(t *testing.T) {
	hiddenStepFails(t, Broken{}, Insert{25}, OutOfOrder{})
	hiddenStepFails(t, Broken{}, Insert{3}, OutOfOrder{})
	hiddenStepFails(t, Broken{}, Choose{"A1"}, OutOfOrder{})
	hiddenStepFails(t, Broken{}, Cancel{}, OutOfOrder{})
	hiddenStepFails(t, Broken{}, Fault{}, OutOfOrder{})
}

func TestRunExample(t *testing.T) {
	hiddenRun(t, []Event{Insert{100}, Choose{"A1"}, Insert{3}, Cancel{}}, Idle{}, []Output{Credit{100}, Vend{"A1", 35}})
}

func TestRunSkipsFailures(t *testing.T) {
	events := []Event{
		Choose{"A1"},
		Insert{25},
		Insert{25},
		Choose{"A1"},
		Insert{10},
		Insert{5},
		Choose{"A1"},
		Fault{},
		Insert{5},
		Repair{},
		Insert{10},
	}
	want := []Output{
		Credit{25},
		Credit{50},
		Credit{60},
		Credit{65},
		Vend{"A1", 0},
		Refund{0},
		Ready{},
		Credit{10},
	}
	hiddenRun(t, events, Collecting{10}, want)
}

func TestRunEmpty(t *testing.T) {
	hiddenRun(t, nil, Idle{}, nil)
}
