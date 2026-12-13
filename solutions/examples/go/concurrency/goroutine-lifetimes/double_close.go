package main

type Poller struct {
	stop chan struct{}
}

func (p *Poller) Close() { close(p.stop) }

func main() {
	p := &Poller{stop: make(chan struct{})}
	defer p.Close() // the deferred Close in main...
	p.Close()       // ...and the one in the shutdown path both run
}
