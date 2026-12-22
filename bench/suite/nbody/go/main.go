// The classic n-body simulation of the Jovian planets: float arithmetic and
// square roots. The five bodies live in one flat []float64, seven slots a
// body: x, y, z, vx, vy, vz, mass. Prints the final energy to 9 decimal
// places.
package main

import (
	"fmt"
	"math"
	"os"
	"strconv"
)

const (
	solarMass   = 4.0 * math.Pi * math.Pi
	daysPerYear = 365.24
)

func advance(b []float64, dt float64) {
	n := len(b) / 7
	for i := 0; i < n; i++ {
		bi := i * 7
		for j := i + 1; j < n; j++ {
			bj := j * 7
			dx := b[bi] - b[bj]
			dy := b[bi+1] - b[bj+1]
			dz := b[bi+2] - b[bj+2]
			d2 := dx*dx + dy*dy + dz*dz
			dist := math.Sqrt(d2)
			mag := dt / (d2 * dist)
			mi := b[bi+6] * mag
			mj := b[bj+6] * mag
			b[bi+3] += -dx * mj
			b[bi+4] += -dy * mj
			b[bi+5] += -dz * mj
			b[bj+3] += dx * mi
			b[bj+4] += dy * mi
			b[bj+5] += dz * mi
		}
	}
	for i := 0; i < n; i++ {
		bi := i * 7
		b[bi] += dt * b[bi+3]
		b[bi+1] += dt * b[bi+4]
		b[bi+2] += dt * b[bi+5]
	}
}

func energy(b []float64) float64 {
	e := 0.0
	n := len(b) / 7
	for i := 0; i < n; i++ {
		bi := i * 7
		m := b[bi+6]
		vx, vy, vz := b[bi+3], b[bi+4], b[bi+5]
		e = e + 0.5*m*(vx*vx+vy*vy+vz*vz)
		for j := i + 1; j < n; j++ {
			bj := j * 7
			dx := b[bi] - b[bj]
			dy := b[bi+1] - b[bj+1]
			dz := b[bi+2] - b[bj+2]
			dist := math.Sqrt(dx*dx + dy*dy + dz*dz)
			e = e - m*b[bj+6]/dist
		}
	}
	return e
}

// fixed9 writes the value to 9 decimal places, rounded half away from zero,
// the same way as the AGL program writes it.
func fixed9(v float64) string {
	sign := ""
	if v < 0 {
		sign = "-"
	}
	scaled := int64(math.Round(math.Abs(v) * 1000000000.0))
	return fmt.Sprintf("%s%d.%09d", sign, scaled/1000000000, scaled%1000000000)
}

func main() {
	steps := 1000
	if len(os.Args) > 1 {
		if v, err := strconv.Atoi(os.Args[1]); err == nil {
			steps = v
		}
	}
	dpy := daysPerYear
	b := []float64{
		// Sun
		0, 0, 0, 0, 0, 0, solarMass,
		// Jupiter
		4.84143144246472090e0, -1.16032004402742839e0, -1.03622044471123109e-1,
		1.66007664274403694e-3 * dpy, 7.69901118419740425e-3 * dpy, -6.90460016972063023e-5 * dpy,
		9.54791938424326609e-4 * solarMass,
		// Saturn
		8.34336671824457987e0, 4.12479856412430479e0, -4.03523417114321381e-1,
		-2.76742510726862411e-3 * dpy, 4.99852801234917238e-3 * dpy, 2.30417297573763929e-5 * dpy,
		2.85885980666130812e-4 * solarMass,
		// Uranus
		1.28943695621391310e1, -1.51111514016986312e1, -2.23307578892655734e-1,
		2.96460137564761618e-3 * dpy, 2.37847173959480950e-3 * dpy, -2.96589568540237556e-5 * dpy,
		4.36624404335156298e-5 * solarMass,
		// Neptune
		1.53796971148509165e1, -2.59193146099879641e1, 1.79258772950371181e-1,
		2.68067772490389322e-3 * dpy, 1.62824170038242295e-3 * dpy, -9.51592254519715870e-5 * dpy,
		5.15138902046611451e-5 * solarMass,
	}
	// Offset the sun's momentum so the system's total is zero.
	px, py, pz := 0.0, 0.0, 0.0
	for i := 0; i < len(b)/7; i++ {
		bi := i * 7
		px = px + b[bi+3]*b[bi+6]
		py = py + b[bi+4]*b[bi+6]
		pz = pz + b[bi+5]*b[bi+6]
	}
	b[3] = -px / solarMass
	b[4] = -py / solarMass
	b[5] = -pz / solarMass
	for s := 0; s < steps; s++ {
		advance(b, 0.01)
	}
	fmt.Println(fixed9(energy(b)))
}
