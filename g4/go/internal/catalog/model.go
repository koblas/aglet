package catalog

import (
	"tariff/internal/fields"
	"tariff/internal/money"
)

// Model is how a charge turns a quantity into an amount: Flat, Graduated,
// Volume or Package.
//
//sumtype:decl
type Model interface{ isModel() }

// Flat has one rate for every unit.
type Flat struct{ Rate money.Rate }

// Graduated fills its tiers in turn, each unit at its own tier's rate.
type Graduated struct{ Tiers []fields.Tier }

// Volume charges all units at the rate of the tier that the quantity is in.
type Volume struct{ Tiers []fields.Tier }

// Package sells units in whole packages.
type Package struct {
	Size  int64
	Price money.Cents
}

func (Flat) isModel()      {}
func (Graduated) isModel() {}
func (Volume) isModel()    {}
func (Package) isModel()   {}
