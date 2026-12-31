module example

go 1.27

require (
	dep.example/good v0.0.0
	dep.example/sneaky v0.0.0
)

replace (
	dep.example/good => ./deps/good
	dep.example/sneaky => ./deps/sneaky
)
