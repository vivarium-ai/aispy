# Versioning
VERSION ?= $(shell (git describe --tags 2>/dev/null || echo "develop") | sed 's/^v//')
REVISION ?= $(shell git rev-parse --short HEAD 2>/dev/null || echo unknown)

export VERSION
export REVISION

# Build configuration (overrideable)
SRCDIR := $(notdir $(CURDIR))
SCRIPTS_DIR ?= ./scripts
PREFIX ?= /usr/local

# Export for scripts
export PREFIX

.PHONY: all help setup config build test install package release clean

all: config build test

##@ Dependencies
setup-dev: ## Setup developer image
	$(SCRIPTS_DIR)/setup-dev.sh

setup-ebpf: ## Setup ebpf component
	$(SCRIPTS_DIR)/setup-ebpf.sh

format: ## Format Rust source code
	$(SCRIPTS_DIR)/format-all.sh

verify-workspace: ## Verify the workspace
	$(SCRIPTS_DIR)/verify-workspace.sh

##@ Development
config: ## Configure the build
	$(SCRIPTS_DIR)/config.sh

build: ## Build the project
	$(SCRIPTS_DIR)/build-workspace.sh

build-cli: ## Build the CLI component
	$(SCRIPTS_DIR)/build-cli.sh

build-library: ## Build the collector library
	$(SCRIPTS_DIR)/build-library.sh

build-macros: ## Build the Rust code macros
	$(SCRIPTS_DIR)/build-macros.sh

build-cuda: ## Build the CUDA instrumentation support
	$(SCRIPTS_DIR)/build-cuda.sh

build-ebpf: ## Build the eBPF collector
	$(SCRIPTS_DIR)/build-ebpf.sh

##@ Testing
test: ## Run tests
	$(SCRIPTS_DIR)/test-workspace.sh

test-cli: ## Run CLI tests
	$(SCRIPTS_DIR)/test-cli.sh

test-ebpf: ## Run eBPF module tests
	$(SCRIPTS_DIR)/test-ebpf.sh

##@ Container Management
build-container: ## Build the Lima container
	$(SCRIPTS_DIR)/build-container.sh

build-nvidia-container: ## Build the Lima container
	$(SCRIPTS_DIR)/build-nvidia-container.sh

##@ Project Management
install: build ## Install the project
	$(SCRIPTS_DIR)/install.sh

package: ## Build release artifacts
	$(SCRIPTS_DIR)/package.sh

release: ## Publish release artifacts
	$(SCRIPTS_DIR)/release.sh

clean: ## Remove all build artifacts
	$(SCRIPTS_DIR)/clean.sh

##@ Documentation
help: ## Display this help
	@awk 'BEGIN {FS = ":.*##"; printf "Makefile Usage:\n  make \033[36m<target>\033[0m\n"} /^[.a-zA-Z_-]+:.*?##/ { printf "  \033[36m%-15s\033[0m %s\n", $$1, $$2 } /^##@/ { printf "\n\033[1m%s\033[0m\n", substr($$0, 5) } ' $(MAKEFILE_LIST)
