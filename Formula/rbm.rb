class Rbm < Formula
  desc "Boot Manager for ROS projects"
  homepage "https://github.com/unnc-aim/rbm"
  url "https://github.com/unnc-aim/rbm/releases/download/v0.1.2/rbm-v0.1.2-macos-arm64.tar.gz"
  # The macOS arm64 tarball, the one named above; the version is read from it.
  sha256 "13bc94efe2f204b53761fa2175f515494a0c87bacbe0b193a4d49197b4f15404"
  license "Apache-2.0"

  on_macos do
    if Hardware::CPU.intel?
      url "https://github.com/unnc-aim/rbm/releases/download/v0.1.2/rbm-v0.1.2-macos-x64.tar.gz"
      sha256 "fbdebc6cf680adcf663a95a4ba3a4122cca04abe6aa5faeecd4aba6333f75cb2"
    end
  end

  on_linux do
    if Hardware::CPU.intel?
      url "https://github.com/unnc-aim/rbm/releases/download/v0.1.2/rbm-v0.1.2-linux-x64.tar.gz"
      sha256 "88c4ad518a5cfd9f745933ce4f09f09fbbdd8d56f4b38ba64406b5e08487cdc7"
    elsif Hardware::CPU.arm64?
      url "https://github.com/unnc-aim/rbm/releases/download/v0.1.2/rbm-v0.1.2-linux-arm64.tar.gz"
      sha256 "819698405831fd9087d3bf8fd8ee255cdc6f6c3b0e167ffbbd38cb86291ef431"
    end
  end

  def install
    bin.install "bin/rbm"
  end

  def caveats
    <<~EOS
      rbm ships its own dynamic shell completion. Install it for your shells with:
        rbm set completion install
    EOS
  end

  test do
    assert_match "rbm #{version}", shell_output("#{bin}/rbm --version")
  end
end
