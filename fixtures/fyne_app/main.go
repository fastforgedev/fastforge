package main

import (
	"fyne.io/fyne/v2"
	"fyne.io/fyne/v2/app"
	"fyne.io/fyne/v2/container"
	"fyne.io/fyne/v2/widget"
)

func main() {
	a := app.New()
	w := a.NewWindow("Fyne App Fixture")
	w.Resize(fyne.NewSize(400, 300))
	w.SetContent(container.NewCenter(widget.NewLabel("Hello, Fyne!")))
	w.ShowAndRun()
}
