package main

import (
	"image/color"
	"log"

	"github.com/hajimehoshi/ebiten/v2"
	"github.com/hajimehoshi/ebiten/v2/ebitenutil"
)

type Game struct{}

func (g *Game) Update() error {
	return nil
}

func (g *Game) Draw(screen *ebiten.Image) {
	screen.Fill(color.RGBA{R: 0x2e, G: 0x34, B: 0x40, A: 0xff})
	ebitenutil.DebugPrint(screen, "Hello, Ebitengine!")
}

func (g *Game) Layout(outsideWidth, outsideHeight int) (int, int) {
	return 400, 300
}

func main() {
	ebiten.SetWindowSize(400, 300)
	ebiten.SetWindowTitle("Ebitengine App Fixture")
	if err := ebiten.RunGame(&Game{}); err != nil {
		log.Fatal(err)
	}
}
