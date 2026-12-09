package g1task

import (
	"reflect"
	"testing"
)

func hiddenRender(t *testing.T, canvas Canvas, want []string) {
	t.Helper()
	got := canvas.Render()
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("Render = %q, want %q", got, want)
	}
}

func TestNewCanvas(t *testing.T) {
	hiddenRender(t, NewCanvas(4, 2, "."), []string{"....", "...."})
	hiddenRender(t, NewCanvas(2, 3, " "), []string{"  ", "  ", "  "})
	hiddenRender(t, NewCanvas(3, 0, "."), nil)
}

func TestSet(t *testing.T) {
	canvas := NewCanvas(4, 3, ".")
	canvas.Set(0, 0, "a")
	canvas.Set(3, 1, "b")
	canvas.Set(1, 2, "c")
	canvas.Set(3, 1, "d")
	hiddenRender(t, canvas, []string{"a...", "...d", ".c.."})
}

func TestSetOutsideIsIgnored(t *testing.T) {
	canvas := NewCanvas(4, 3, ".")
	canvas.Set(4, 0, "x")
	canvas.Set(0, 3, "x")
	canvas.Set(-1, 1, "x")
	canvas.Set(1, -1, "x")
	canvas.Set(3, 2, "y")
	hiddenRender(t, canvas, []string{"....", "....", "...y"})
}

func TestHLineAndVLine(t *testing.T) {
	canvas := NewCanvas(6, 4, ".")
	canvas.HLine(1, 0, 4, "-")
	canvas.VLine(0, 1, 2, "|")
	canvas.HLine(2, 3, 1, "=")
	canvas.VLine(5, 3, 0, "!")
	canvas.HLine(0, 2, -3, "!")
	hiddenRender(t, canvas, []string{".----.", "|.....", "|.....", "..=..."})
}

func TestLinesAreClipped(t *testing.T) {
	canvas := NewCanvas(5, 3, ".")
	canvas.HLine(3, 1, 9, "-")
	canvas.HLine(-2, 2, 4, "=")
	canvas.VLine(1, -1, 3, "|")
	canvas.VLine(4, 2, 5, "#")
	canvas.HLine(0, 7, 5, "!")
	hiddenRender(t, canvas, []string{".|...", ".|.--", "==..#"})
}

func TestRectOutline(t *testing.T) {
	canvas := NewCanvas(7, 5, ".")
	canvas.Rect(1, 1, 5, 3, false, "#")
	hiddenRender(t, canvas, []string{".......", ".#####.", ".#...#.", ".#####.", "......."})
	canvas.Rect(0, 0, 2, 5, false, "o")
	hiddenRender(t, canvas, []string{"oo.....", "oo####.", "oo...#.", "oo####.", "oo....."})
}

func TestRectFilled(t *testing.T) {
	canvas := NewCanvas(7, 5, ".")
	canvas.Rect(2, 1, 4, 3, true, "#")
	hiddenRender(t, canvas, []string{".......", "..####.", "..####.", "..####.", "......."})
	canvas.Rect(3, 2, 3, 4, false, "o")
	canvas.Rect(0, 4, 1, 1, false, "x")
	hiddenRender(t, canvas, []string{".......", "..####.", "..#ooo.", "..#o#o.", "x..o.o."})
}

func TestRectEdgeCases(t *testing.T) {
	canvas := NewCanvas(5, 4, ".")
	canvas.Rect(1, 1, 0, 3, true, "!")
	canvas.Rect(1, 1, 3, -1, false, "!")
	canvas.Rect(3, 2, 4, 4, true, "#")
	canvas.Rect(-1, -1, 3, 3, false, "o")
	canvas.Rect(0, 3, 3, 1, false, "=")
	hiddenRender(t, canvas, []string{".o...", "oo...", "...##", "===##"})
}
