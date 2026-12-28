// Проверка записи: файл открывается и в нём есть видео. swift check-mov.swift файл.mov
import AVFoundation

let asset = AVURLAsset(url: URL(fileURLWithPath: CommandLine.arguments[1]))
let done = DispatchSemaphore(value: 0)
var ok = false
Task {
    do {
        let video = try await asset.loadTracks(withMediaType: .video)
        let audio = try await asset.loadTracks(withMediaType: .audio)
        let seconds = try await asset.load(.duration).seconds
        let size = try await video.first?.load(.naturalSize) ?? .zero
        print("видео: \(video.count), звук: \(audio.count), секунд: \(seconds), размер: \(size)")
        ok = !video.isEmpty && seconds > 0
    } catch {
        print("не открывается: \(error)")
    }
    done.signal()
}
done.wait()
exit(ok ? 0 : 1)
