from django.urls import path
from audit.views import detail

urlpatterns = build_patterns([path("generated/", detail)])
